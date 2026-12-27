//! `uninstall`: removes K3s, RKE2 or `KubeSolo` from this host with the distribution's own
//! uninstall, then the files zeatend wrote. Volumes stay unless `--delete-volumes` is given.
//!
//! K3s and RKE2 bring `k3s-uninstall.sh`, `k3s-agent-uninstall.sh` and `rke2-uninstall.sh`.
//! zeatend installs only the `kubesolo` binary and its unit, without `kubesoloctl`, so it removes
//! `KubeSolo` itself, as `kubesoloctl uninstall --purge` does. What to remove is planned in
//! [`zeatend_plan::uninstall`].
//!
//! zeatend makes no Kubernetes API writes, so a node that joined a cluster stays in the cluster's
//! node list. The output names the `kubectl delete node` to run on a server.

mod mounts;
mod stop;
mod volumes;

use std::fs;
use std::io::{BufRead as _, IsTerminal as _};
use std::path::{Path, PathBuf};

use zeatend_host::{HostError, cmd, facts, files, systemd};
use zeatend_plan::kubesolo::CNI_CONFIG;
use zeatend_plan::telemetry::{Action, Run};
use zeatend_plan::uninstall::{self, Node, POD_CIDR, PodRoute, Remove};

use crate::{InstallError, load, output, telemetry};

/// Whether there is something to remove under `root`.
fn pending(root: &Path, remove: &Remove) -> bool {
    let path = at(root, remove.path());
    match remove {
        Remove::Tree(_) => path.symlink_metadata().is_ok(),
        Remove::EmptyDir(_) => fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none()),
    }
}

/// `path` under `root`.
fn at(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

pub(crate) fn exists(root: &Path, path: &str) -> bool {
    at(root, path).symlink_metadata().is_ok()
}

#[derive(serde::Deserialize)]
struct Network {
    name: String,
    #[serde(default)]
    plugins: Vec<Plugin>,
}

#[derive(serde::Deserialize)]
struct Plugin {
    #[serde(rename = "type")]
    kind: String,
    bridge: Option<String>,
}

fn solo_network(root: &Path) -> Option<Network> {
    let path = at(root, CNI_CONFIG);
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let network: Network = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let named = network.name == "kubesolo" || network.name.starts_with("kubesolo-");
    (named && network.plugins.iter().any(|p| p.kind == "bridge")).then_some(network)
}

fn host_plan(root: &Path) -> uninstall::Uninstall {
    let mut plan = uninstall::plan(uninstall::detect(|path| exists(root, path)));
    plan.keep.retain(|path| exists(root, path));
    if plan.nodes.is_empty() && solo_network(root).is_some() {
        plan.keep.retain(|path| path != CNI_CONFIG);
        plan.remove.insert(0, Remove::Tree(CNI_CONFIG.to_owned()));
    }
    plan
}

pub(crate) async fn run(
    config: &Path,
    yes: bool,
    delete_volumes: bool,
) -> Result<(), InstallError> {
    load::has_config(config)?;
    if systemd::booted() {
        let installs =
            systemd::running_services(&format!("{}*.service", crate::unit::PREFIX)).await?;
        if let Some(unit) = installs.first() {
            return Err(InstallError::InstallRuns(unit.clone()));
        }
    }
    let root = Path::new("/");
    let plan = host_plan(root);
    let remove: Vec<&str> = plan
        .remove
        .iter()
        .filter(|r| pending(root, r))
        .map(Remove::path)
        .collect();
    let (volumes, stashed) = volumes::inspect(root, &plan.volumes, delete_volumes)?;
    let kept_configs: Vec<&str> = std::iter::once(load::DEFAULT_CONFIG)
        .filter(|path| exists(root, path))
        .collect();
    let volumes_to_delete = delete_volumes && !volumes.is_empty();
    if plan.nodes.is_empty() && remove.is_empty() && !stashed && !volumes_to_delete {
        output::line(
            "Nothing to remove: K3s, RKE2 and KubeSolo are not installed on this host, and zeatend left no files.",
        );
        let kept = uninstall::kept(&plan, &volumes, false, &kept_configs);
        if !kept.is_empty() {
            output::line(&format!("These stay:\n  {}", kept.join("\n  ")));
        }
        return Ok(());
    }
    let mounts = fs::read_to_string("/proc/mounts").map_err(io("/proc/mounts"))?;
    if let Some((mount, path)) = mounts::blocking_mounts(
        &mounts,
        &plan.volumes,
        delete_volumes,
        plan.nodes
            .iter()
            .any(|n| n.distribution == zeatend_plan::cluster::Distribution::KubeSolo),
    )
    .first()
    {
        return Err(InstallError::VolumesOnMount {
            path,
            mount: mount.clone(),
        });
    }
    output::line(
        uninstall::describe(&plan, &remove, &volumes, delete_volumes, &kept_configs).trim_end(),
    );
    let run = plan_event(config, &plan.nodes);
    if !yes {
        confirm()?;
    }
    if let Some(run) = run {
        // Sent before the files are removed, so the installation ID is still there to read.
        telemetry::started(run);
    }

    let name = facts::installed_node_name(root);
    for node in &plan.nodes {
        output::step(&format!("Stopping {}", node.title()));
        stop::stop(*node).await?;
    }
    if !delete_volumes {
        volumes::stash(root, &plan.volumes)?;
    }
    uninstall_nodes(root, &plan.nodes).await?;
    output::step("Removing zeatend's files");
    remove_trees(root, &plan.remove)?;
    if delete_volumes {
        output::step("Removing the volumes");
        volumes::delete(root, &plan.volumes)?;
    } else {
        volumes::restore(root, &plan.volumes)?;
    }
    remove_empty_dirs(root, &plan.remove)?;
    if !plan.nodes.is_empty() {
        systemd::daemon_reload().await?;
    }

    output::step("Done");
    if plan.nodes.is_empty() {
        output::line("zeatend's files are removed from this host.");
    } else {
        let titles: Vec<String> = plan.nodes.iter().map(|n| n.title()).collect();
        output::line(&format!(
            "{} is removed from this host.",
            titles.join(" and ")
        ));
    }
    if plan.nodes.iter().any(|n| n.joined) {
        output::line(&uninstall::leave_text(name.as_deref()));
    }
    Ok(())
}

/// Takes the configuration's telemetry key and sends `zeatend_plan`. A configuration that cannot
/// be read may hold `telemetry: false`, so nothing is sent then.
fn plan_event(config: &Path, nodes: &[Node]) -> Option<Run> {
    let (document, _) = load::document_or_defaults(config).ok()?;
    telemetry::use_config(document.telemetry());
    telemetry::announce();
    let run = telemetry_run(nodes)?;
    telemetry::planned::<(), ()>(run.clone(), &Ok(()));
    Some(run)
}

/// The telemetry run of an uninstall of `nodes`: the first node names the distribution and role.
fn telemetry_run(nodes: &[Node]) -> Option<Run> {
    let node = nodes.first()?;
    Some(telemetry::run(
        node.distribution,
        node.role,
        Action::Uninstall,
    ))
}

/// Run each uninstall script and check for leftover plugin routes.
async fn uninstall_nodes(root: &Path, nodes: &[Node]) -> Result<(), InstallError> {
    for node in nodes {
        if let Some(script) = node.script().filter(|s| exists(root, s)) {
            output::step(&format!("Running {script}"));
            cmd::run(script, &[], None).await?;
        }
    }
    if !nodes.is_empty() {
        output::step(&format!("Checking routes in the pod network {POD_CIDR}"));
        let bridge = solo_network(root).and_then(|network| {
            network
                .plugins
                .into_iter()
                .find(|plugin| plugin.kind == "bridge")?
                .bridge
        });
        remove_pod_routes(bridge.as_deref()).await?;
    }
    Ok(())
}

/// Asks before anything is removed.
fn confirm() -> Result<(), InstallError> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        return Err(InstallError::NoTerminal);
    }
    output::err("Remove? Type yes to go on:");
    let mut answer = String::new();
    stdin
        .lock()
        .read_line(&mut answer)
        .map_err(InstallError::Stdin)?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(InstallError::NotConfirmed)
    }
}

/// Deletes the routes into the pod network that the network plugin added and the distribution's
/// uninstall left, so a later install on this host can reach its own pods.
async fn remove_pod_routes(bridge: Option<&str>) -> Result<(), InstallError> {
    let routes = cmd::run("ip", &["-4", "route", "show"], None).await?;
    let interfaces = Path::new("/sys/class/net");
    let gone =
        |dev: &str| interfaces.is_dir() && matches!(interfaces.join(dev).try_exists(), Ok(false));
    for route in uninstall::pod_routes(&routes, bridge, gone) {
        match route {
            PodRoute::Keep(line) => output::line(&format!("Keeping route: {line}")),
            PodRoute::Delete(args) => {
                cmd::run("ip", &args, None).await?;
            }
        }
    }
    Ok(())
}

fn remove_trees(root: &Path, remove: &[Remove]) -> Result<(), InstallError> {
    for item in remove {
        if let Remove::Tree(path) = item {
            remove_tree(&at(root, path))?;
        }
    }
    Ok(())
}

fn remove_empty_dirs(root: &Path, remove: &[Remove]) -> Result<(), InstallError> {
    for item in remove {
        if let Remove::EmptyDir(_) = item
            && pending(root, item)
        {
            let path = at(root, item.path());
            fs::remove_dir(&path).map_err(io(&path))?;
        }
    }
    Ok(())
}

fn io(path: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> HostError {
    let path = path.as_ref().to_path_buf();
    move |source| HostError::Io { path, source }
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, HostError> {
    match path.symlink_metadata() {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(path)(e)),
    }
}

/// Removes a file, or a directory with everything in it. A missing path is not an error.
fn remove_tree(path: &Path) -> Result<(), InstallError> {
    match metadata(path)? {
        Some(meta) if meta.is_dir() => fs::remove_dir_all(path).map_err(io(path))?,
        Some(_) => files::remove(path)?,
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use zeatend_plan::cluster::Distribution;
    use zeatend_plan::config::Role;
    use zeatend_plan::record::RECORD_FILE;
    use zeatend_plan::uninstall::{LONGHORN, Uninstall, ZEABUR_STORAGE};
    use zeatend_plan::{k3s, kubesolo};

    use super::*;

    const K3S_LOCAL_PATH: &str = "/var/lib/rancher/k3s/storage";
    const RANCHER_STATE_DIR: &str = "/var/lib/rancher/zeatend";
    const KUBESOLO_BINARY: &str = "/usr/local/bin/kubesolo";
    const KUBESOLO_DATA_DIR: &str = "/var/lib/kubesolo";
    const KUBESOLO_STATE_DIR: &str = "/var/lib/zeatend";
    const KUBESOLO_KUBECTL: &str = "/var/lib/zeatend/bin/kubectl";
    const KUBESOLO_LOCAL_PATH: &str = "/var/lib/kubesolo/local-path-storage";

    const K3S_SERVER: Node = Node::new(Distribution::K3s, Role::Server, false);
    const KUBESOLO: Node = Node::new(Distribution::KubeSolo, Role::Server, false);

    fn touch(root: &Path, path: &str) {
        let path = at(root, path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }

    /// What `run` does after the nodes stopped, with the uninstall script's removal in between.
    fn clean(root: &Path, plan: &Uninstall, delete_volumes: bool, script_removes: &str) {
        if !delete_volumes {
            volumes::stash(root, &plan.volumes).unwrap();
        }
        remove_tree(&at(root, script_removes)).unwrap();
        remove_trees(root, &plan.remove).unwrap();
        if delete_volumes {
            volumes::delete(root, &plan.volumes).unwrap();
        } else {
            volumes::restore(root, &plan.volumes).unwrap();
        }
        remove_empty_dirs(root, &plan.remove).unwrap();
    }

    #[test]
    fn only_a_kubesolo_network_is_removed_with_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, CNI_CONFIG);
        assert!(host_plan(root).keep.iter().any(|path| path == CNI_CONFIG));
        touch(root, "/etc/sysctl.d/60-zeatend-inotify.conf");
        for name in ["bridge", "kubesolo"] {
            let network = serde_json::json!({"name": name, "plugins": [{"type": "bridge", "bridge": "cni0"}]});
            fs::write(at(root, CNI_CONFIG), network.to_string()).unwrap();
            let plan = host_plan(root);
            let text = uninstall::describe(&plan, &[], &[], false, &[]);
            assert_eq!(text.contains(CNI_CONFIG), name == "bridge");
            clean(root, &plan, false, "/nothing");
            assert_eq!(exists(root, CNI_CONFIG), name == "bridge");
        }
        assert!(!exists(root, "/etc/sysctl.d/60-zeatend-inotify.conf"));
    }

    #[test]
    fn an_uninstall_reports_its_node_with_the_uninstall_action() {
        let run = telemetry_run(&[K3S_SERVER]).unwrap();
        assert_eq!(run.action, Action::Uninstall);
        assert_eq!(run.distribution, Distribution::K3s);
        assert_eq!(run.role, Role::Server);
        // A host with only zeatend's files has no distribution to report.
        assert_eq!(telemetry_run(&[]), None);
    }

    #[test]
    fn k3s_volumes_stay_where_they_were_and_the_rest_goes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let volume = format!("{K3S_LOCAL_PATH}/pvc-1/data");
        touch(root, &volume);
        touch(root, &format!("{LONGHORN}/replicas/r"));
        touch(root, &format!("{RANCHER_STATE_DIR}/{RECORD_FILE}"));
        touch(root, &format!("{RANCHER_STATE_DIR}/downloads/v1/k3s"));
        touch(root, "/etc/sysctl.d/60-k3s-cis.conf");
        touch(root, "/etc/sysctl.d/60-zeatend-inotify.conf");
        touch(root, "/etc/systemd/logind.conf.d/99-kubelet.conf");
        touch(root, k3s::MEMORY_DROP_IN);
        touch(root, "/var/lib/rancher/k3s/server/db/state.db");
        touch(root, load::DEFAULT_CONFIG);
        let k3s = uninstall::plan(vec![K3S_SERVER]);
        clean(root, &k3s, false, "/var/lib/rancher/k3s");

        assert!(exists(root, &volume));
        assert!(exists(root, &format!("{LONGHORN}/replicas/r")));
        assert!(exists(root, load::DEFAULT_CONFIG));
        for gone in [
            RANCHER_STATE_DIR,
            "/etc/sysctl.d/60-k3s-cis.conf",
            "/etc/sysctl.d/60-zeatend-inotify.conf",
            "/etc/systemd/logind.conf.d/99-kubelet.conf",
            "/etc/systemd/system/k3s.service.d",
            "/var/lib/rancher/k3s/server",
            "/var/lib/rancher/.zeatend-kept-k3s-storage",
        ] {
            assert!(!exists(root, gone), "{gone}");
        }
        // A second run finds nothing to remove.
        let again = uninstall::plan(uninstall::detect(|p| exists(root, p)));
        assert_eq!(again.nodes, Vec::new());
        assert!(!again.remove.iter().any(|r| pending(root, r)), "{again:?}");
    }

    #[test]
    fn delete_volumes_removes_them_too() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, &format!("{KUBESOLO_LOCAL_PATH}/pvc-1/data"));
        touch(root, &format!("{ZEABUR_STORAGE}/a"));
        touch(root, "/var/lib/kubesolo/kine/state.db");
        touch(root, KUBESOLO_KUBECTL);
        touch(root, kubesolo::KUBECONFIG);
        touch(root, KUBESOLO_BINARY);
        let solo = uninstall::plan(vec![KUBESOLO]);
        clean(root, &solo, true, KUBESOLO_DATA_DIR);
        for gone in [
            KUBESOLO_DATA_DIR,
            ZEABUR_STORAGE,
            KUBESOLO_STATE_DIR,
            "/etc/zeatend",
            KUBESOLO_BINARY,
        ] {
            assert!(!exists(root, gone), "{gone}");
        }
    }

    #[test]
    fn kubesolo_volumes_survive_the_removal_of_its_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let volume = format!("{KUBESOLO_LOCAL_PATH}/pvc-1/data");
        touch(root, &volume);
        touch(root, "/var/lib/kubesolo/kine/state.db");
        clean(root, &uninstall::plan(vec![KUBESOLO]), false, "/nothing");
        assert!(exists(root, &volume));
        assert!(!exists(root, "/var/lib/kubesolo/kine"));
    }

    #[test]
    fn conflicting_volume_paths_are_detected_before_stopping_the_node() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, &format!("{K3S_LOCAL_PATH}/new"));
        touch(root, "/var/lib/rancher/.zeatend-kept-k3s-storage/old");
        let volumes = K3S_SERVER.volumes();
        assert!(matches!(
            volumes::inspect(root, &volumes, false),
            Err(InstallError::StashExists { .. })
        ));
        assert_eq!(
            volumes::inspect(root, &volumes, true).unwrap(),
            (vec![K3S_LOCAL_PATH], true)
        );
    }

    #[test]
    fn a_failed_lookup_is_not_a_missing_volume() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, "/var/lib/rancher");
        let volumes = K3S_SERVER.volumes();
        assert!(volumes::inspect(root, &volumes, false).is_err());
        assert!(volumes::stash(root, &volumes).is_err());
        assert!(volumes::restore(root, &volumes).is_err());
        assert!(volumes::delete(root, &volumes).is_err());
    }

    #[test]
    fn volumes_from_an_uninstall_that_stopped_are_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(
            root,
            "/var/lib/rancher/.zeatend-kept-k3s-storage/pvc-1/data",
        );
        let leftovers = uninstall::plan(Vec::new());
        assert_eq!(
            volumes::inspect(root, &leftovers.volumes, false).unwrap(),
            (vec![K3S_LOCAL_PATH], true)
        );
        clean(root, &leftovers, false, "/nothing");
        assert!(exists(root, &format!("{K3S_LOCAL_PATH}/pvc-1/data")));
    }
}
