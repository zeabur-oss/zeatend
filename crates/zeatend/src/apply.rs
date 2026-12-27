//! `plan` and `apply` on the first server of a cluster: K3s, RKE2 or `KubeSolo`. Each step checks
//! what is already there, so `apply` runs again safely.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use k8s_openapi::api::apps::v1::DaemonSet;
use k8s_openapi::api::core::v1::ConfigMap;
use k8s_openapi::apimachinery::pkg::version::Info;
use zeatend_host::kubectl::{self, Kubectl};
use zeatend_host::{HostError, archive, cmd, download, facts, files, longhorn, preflight, systemd};
use zeatend_plan::cluster::{
    self, APPARMOR_PROFILE, Addon, Distribution, HelmChart, HostFile, ObjectList, Rancher,
};
use zeatend_plan::config::{Component, Config, Role};
use zeatend_plan::finding::{Check, Finding, Status};
use zeatend_plan::longhorn::Prep;
use zeatend_plan::plan::{self, ClusterPlan, Plan, Release};
use zeatend_plan::precondition::{Change, Preconditions, RecordState};
use zeatend_plan::record::{RECORD_FILE, Record};
use zeatend_plan::rke2::{ETCD_USER, PREFIX};
use zeatend_plan::steps::Step;
use zeatend_plan::telemetry::{Action, Command, Run};
use zeatend_plan::upgrade::{Kubernetes, release_tag};
use zeatend_plan::{k3s, ports};

use crate::{InstallError, i18n, output, render, telemetry};

/// The file in a state directory that says a restart is owed.
const RESTART_OWED: &str = "restart-owed";

/// Whether an earlier `apply` changed the host and stopped before the service restarted.
pub(crate) fn restart_owed(state_dir: &str) -> bool {
    Path::new(state_dir).join(RESTART_OWED).exists()
}

/// Records that a restart is owed. Call it before the files or the binary change, so an `apply`
/// that stops before the restart restarts the service on the next run.
pub(crate) fn owe_restart(state_dir: &str) -> Result<(), InstallError> {
    files::write(&Path::new(state_dir).join(RESTART_OWED), 0o600, b"")?;
    Ok(())
}

/// Records that the service runs with the files and the binary on disk.
pub(crate) fn restarted(state_dir: &str) -> Result<(), InstallError> {
    files::remove(&Path::new(state_dir).join(RESTART_OWED))?;
    Ok(())
}

/// Announces the steps of an install in the order of their list, such as
/// [`Step::install`], as `n/total` and the step.
pub(crate) struct Steps {
    list: Vec<Step>,
    next: usize,
}

impl Steps {
    pub(crate) const fn new(list: Vec<Step>) -> Self {
        Self { list, next: 0 }
    }

    /// Announces `step`.
    ///
    /// # Errors
    ///
    /// When `step` is not the next step of the list.
    pub(crate) fn start(&mut self, step: Step) -> Result<(), InstallError> {
        let expected = self.list.get(self.next).copied();
        if expected != Some(step) {
            return Err(InstallError::StepOrder {
                expected: expected.map_or("none", Step::name),
                found: step.name(),
            });
        }
        self.next += 1;
        if let Some(phase) = step.telemetry() {
            telemetry::reached(phase);
        }
        output::step(&format!(
            "{}/{} {}",
            self.next,
            self.list.len(),
            (i18n::messages().step)(step)
        ));
        Ok(())
    }
}

/// The admin `kubectl` of a first server.
pub(crate) fn admin_kubectl(distribution: Distribution) -> Kubectl {
    if distribution.rancher().is_some() {
        Kubectl::admin(distribution)
    } else {
        crate::kubesolo::kubectl()
    }
}

pub(crate) async fn show_plan(config: &Config, json: bool) -> Result<(), InstallError> {
    let run = telemetry::run(config.distribution, Role::Server, Action::Install);
    let plan = install_plan(config).await;
    telemetry::planned(run.clone(), &plan);
    let plan = plan?;
    if json {
        return crate::print_json(&plan);
    }
    output::line(render::plan(&plan).trim_end());
    output::step(i18n::messages().checking_host);
    let failed = show_checks(
        config.distribution,
        Role::Server,
        config.host.require_encrypted_disk,
        config.network.interface.as_deref(),
    )
    .await;
    if !failed.is_empty() {
        telemetry::checks_failed(run, Command::Plan, &failed);
        output::line(i18n::messages().apply_stops);
    }
    Ok(())
}

/// Installs the first node: K3s, RKE2 or `KubeSolo`. With `reviewed`, the preconditions of a
/// reviewed plan, it stops unless the plan made now still meets them.
pub(crate) async fn run(
    config: &Config,
    reviewed: Option<&Preconditions>,
) -> Result<(), InstallError> {
    let plan = install_plan(config).await?;
    output::line(render::plan(&plan).trim_end());
    check_reviewed(reviewed, &plan.preconditions)?;
    let run = telemetry::run(config.distribution, Role::Server, Action::Install);
    let mut steps = Steps::new(Step::install(config.distribution, plan.longhorn.is_some()));
    steps.start(Step::CheckHost)?;
    check_host(
        config.distribution,
        Role::Server,
        config.host.require_encrypted_disk,
        config.network.interface.as_deref(),
        &run,
    )
    .await?;
    telemetry::started(run);
    prepare_longhorn(plan.longhorn.as_ref(), &mut steps).await?;
    match &plan.release {
        Release::Cluster(cluster) => run_cluster(config, &plan, cluster, &mut steps).await,
        Release::KubeSolo(solo) => crate::kubesolo::run(config, &plan, solo, &mut steps).await,
    }
}

/// Installs the first server of K3s or RKE2 and waits until it is ready.
async fn run_cluster(
    config: &Config,
    plan: &Plan,
    cluster: &ClusterPlan,
    steps: &mut Steps,
) -> Result<(), InstallError> {
    let rancher = cluster.distribution;
    let layout = config.distribution.layout();
    let kubectl = Kubectl::admin(config.distribution);
    let install = ClusterInstall {
        cluster,
        files: &plan.host_files,
        removed: &plan.removed_files,
        server: true,
    };
    let restarted = install_cluster(&install, steps).await?;
    let name = plan.node_name.clone();
    let messages = i18n::messages();
    steps.start(Step::WaitReady)?;
    output::note(&(messages.waiting_for_node)(&name));
    wait_server_ready(&kubectl, &name, restarted.then(|| install.unit())).await?;
    if let Some(iface) = &plan.canal_iface {
        roll_canal(&kubectl, iface).await?;
    }
    steps.start(Step::WaitRemoved)?;
    wait_removed(&kubectl, rancher, &config.disable).await?;
    steps.start(Step::ProtectCertificates)?;
    files::set_modes(Path::new(rancher.paths().tls_dir), ".crt", 0o600)?;

    steps.start(Step::WriteRecord)?;
    write_record(
        Path::new(layout.state_dir),
        &Record::new(plan.distribution, plan.release.version()),
    )?;

    output::step(messages.done);
    let host = reachable_host(&config.host.tls_san).await;
    // The `server:` URL in the admin kubeconfig that K3s and RKE2 write.
    let loopback = ports::api_server_url("127.0.0.1", ports::API_SERVER);
    let url = host
        .as_deref()
        .map(|host| ports::api_server_url(host, ports::API_SERVER));
    output::line(&(messages.ready)(&i18n::Ready {
        cluster: &format!("{} {}", config.distribution.title(), plan.release.version()),
        node: &name,
        kubectl: &format!(
            "sudo {} --kubeconfig {}",
            layout.kubectl, layout.admin_kubeconfig
        ),
        kubeconfig: layout.admin_kubeconfig,
        host: host.as_deref(),
        rewrite: url.as_deref().map(|url| (loopback.as_str(), url)),
        add_nodes: true,
    }));
    Ok(())
}

async fn wait_server_ready(
    kubectl: &Kubectl,
    name: &str,
    restarted: Option<&str>,
) -> Result<(), InstallError> {
    kubectl.wait_ready(Duration::from_mins(10)).await?;
    crate::join::wait_node_ready(kubectl, name, restarted).await
}

/// Waits until Canal's `ConfigMap` names `iface`, rolls the `rke2-canal` `DaemonSet` when its pods
/// started with another interface, and waits until every pod runs the current template. The pods
/// read the `ConfigMap` only when they start, and the chart does not roll them when it changes, so
/// without this a first server keeps the default route, and a changed `network.interface` takes
/// effect only where a pod restarts.
pub(crate) async fn roll_canal(kubectl: &Kubectl, iface: &str) -> Result<(), InstallError> {
    const NAMESPACE: &str = "kube-system";
    kubectl::poll(
        Duration::from_mins(10),
        "the rke2-canal-config ConfigMap to take the interface",
        async || {
            let map: Option<ConfigMap> = kubectl
                .get("configmap", "rke2-canal-config", Some(NAMESPACE))
                .await?;
            Ok::<_, InstallError>(
                map.and_then(|m| m.data)
                    .and_then(|data| data.get("canal_iface").cloned())
                    .is_some_and(|value| value == iface),
            )
        },
    )
    .await?;
    let daemon_set: Option<DaemonSet> = kubectl
        .get("daemonset", "rke2-canal", Some(NAMESPACE))
        .await?;
    let annotation = daemon_set
        .and_then(|d| d.spec.template.metadata?.annotations)
        .and_then(|a| a.get(cluster::CANAL_IFACE_ANNOTATION).cloned());
    if let Some(patch) = cluster::canal_rollout(annotation.as_deref(), iface) {
        output::note(&(i18n::messages().restarting_canal)(iface));
        kubectl
            .patch(NAMESPACE, "daemonset/rke2-canal", &patch)
            .await?;
    }
    kubectl
        .rollout(NAMESPACE, "daemonset/rke2-canal", Duration::from_mins(10))
        .await?;
    Ok(())
}

/// The address a person's computer reaches this server at: the first of `host.tlsSan`, else the
/// host's first address.
pub(crate) async fn reachable_host(tls_san: &[String]) -> Option<String> {
    match tls_san.first() {
        Some(name) => Some(name.clone()),
        None => facts::addresses().await.into_iter().next(),
    }
}

/// Waits until the server removes the components in `disable`, so that a later `apply` that
/// turns a component on again does not restart the server before the removal completes (see
/// `cluster::left_to_remove`).
async fn wait_removed(
    kubectl: &Kubectl,
    rancher: Rancher,
    disable: &[Component],
) -> Result<(), InstallError> {
    if disable.is_empty() {
        return Ok(());
    }
    kubectl::poll(
        Duration::from_mins(10),
        &format!(
            "{} to remove the components that disable turns off",
            rancher.distribution().title()
        ),
        async || {
            let addons: ObjectList<Addon> = kubectl
                .raw("/apis/k3s.cattle.io/v1/namespaces/kube-system/addons")
                .await?;
            let charts: ObjectList<HelmChart> = kubectl
                .raw("/apis/helm.cattle.io/v1/namespaces/kube-system/helmcharts")
                .await?;
            Ok::<_, InstallError>(
                cluster::left_to_remove(rancher, disable, &addons.items, &charts.items, |file| {
                    Path::new(file).exists()
                })
                .is_empty(),
            )
        },
    )
    .await
}

/// The Kubernetes version the API server behind `kubectl` reports; `None` when it does not answer.
pub(crate) async fn running_kubernetes(kubectl: &Kubectl) -> Option<Kubernetes> {
    let version: Info = kubectl.raw("/version").await.ok()?;
    Kubernetes::parse(&version.git_version)
}

/// The plan of the first node, K3s, RKE2 or `KubeSolo`, with the install record and the running
/// Kubernetes version read from the host.
pub(crate) async fn install_plan(config: &Config) -> Result<Plan, InstallError> {
    let layout = config.distribution.layout();
    let mut facts = facts::read(config.network.interface.as_deref()).await?;
    if config.storage.longhorn {
        facts.longhorn = Some(longhorn::read().await);
    }
    crate::registry::read(
        &mut facts,
        config.distribution,
        Role::Server,
        &config.registry_hosts,
    )?;
    facts.installed = installed_release(Path::new(layout.binary)).await;
    facts.record = read_record(Path::new(layout.state_dir))?;
    if facts.record.is_some() {
        facts.kubernetes = running_kubernetes(&admin_kubectl(config.distribution)).await;
    }
    let mut plan = plan::plan(config, &facts)?;
    plan.preconditions = preconditions(
        &written_files(&plan.host_files, plan.longhorn.as_ref()),
        &plan.removed_files,
        plan.facts.installed.clone(),
        plan.facts.record.as_ref(),
        &Record::new(plan.distribution, plan.release.version()),
    )?;
    let installed = plan.preconditions.release.found.as_deref();
    let release = match &plan.release {
        Release::Cluster(cluster) => {
            planned_release(cluster, layout.server_unit, installed, &mut plan.findings)
        }
        Release::KubeSolo(_) => None,
    };
    if let Some(changes) = &mut plan.changes {
        let mut pending = changed_files(plan.host_files.iter());
        pending.extend(plan.removed_files.iter().cloned());
        // A new release is shown as such, not as its binary.
        pending.extend(release.filter(|path| changes.version.is_none() || path != layout.binary));
        changes.set_host_files(pending);
        if let Release::KubeSolo(solo) = &plan.release {
            changes.restart |= installed != Some(solo.version.as_str());
        }
        changes.restart |= restart_owed(layout.state_dir);
    }
    if let Release::KubeSolo(_) = plan.release {
        crate::kubesolo::add_kubeconfig(&mut plan)?;
    }
    Ok(plan)
}

/// The files a plan writes: the distribution's, then Longhorn's.
pub(crate) fn written_files(host_files: &[HostFile], longhorn: Option<&Prep>) -> Vec<HostFile> {
    host_files
        .iter()
        .chain(longhorn.into_iter().flat_map(|prep| &prep.files))
        .cloned()
        .collect()
}

/// Makes the changes Longhorn needs on this node, before the distribution starts, so that
/// Longhorn finds them on every node it schedules to. It is [`Step::PrepareLonghorn`], which
/// `steps` has only when the plan has `prep`.
pub(crate) async fn prepare_longhorn(
    prep: Option<&Prep>,
    steps: &mut Steps,
) -> Result<(), InstallError> {
    let Some(prep) = prep else {
        return Ok(());
    };
    steps.start(Step::PrepareLonghorn)?;
    longhorn::apply(prep, |step| output::note(&render::longhorn_step(step))).await?;
    Ok(())
}

/// What a plan that writes `files`, installs the release and writes `record` finds
/// on the host now and leaves there.
pub(crate) fn preconditions(
    files: &[HostFile],
    removed: &[String],
    installed: Option<String>,
    found_record: Option<&Record>,
    record: &Record,
) -> Result<Preconditions, InstallError> {
    let mut found = std::collections::BTreeMap::new();
    for file in files {
        let change = Change {
            found: file_sha256(Path::new(&file.path))?,
            leaves: Some(plan_digest(Path::new(&file.path), file.content.as_bytes())?),
        };
        found.insert(file.path.clone(), change);
    }
    for path in removed {
        let change = Change {
            found: file_sha256(Path::new(path))?,
            leaves: None,
        };
        found.insert(path.clone(), change);
    }
    Ok(Preconditions {
        files: found,
        release: Change {
            found: installed,
            leaves: record.version.clone(),
        },
        record: Change {
            found: found_record.map(RecordState::from),
            leaves: Some(record.into()),
        },
        generated: std::collections::BTreeMap::new(),
    })
}

fn plan_digest(path: &Path, bytes: &[u8]) -> Result<String, InstallError> {
    use zeatend_plan::registry::{review_toml, review_yaml};
    let review = match path.file_name().and_then(|n| n.to_str()) {
        Some("registries.yaml") => review_yaml,
        Some("hosts.toml") => review_toml,
        _ => return Ok(download::sha256(bytes)),
    };
    let public = std::str::from_utf8(bytes)
        .ok()
        .and_then(review)
        .ok_or_else(|| zeatend_plan::PlanError::HostFile {
            path: path.display().to_string(),
            reason: "it has settings that zeatend does not write. Move the file away, add its \
                     mirrors and hosts to zeatend's configuration, and run zeatend again"
                .to_owned(),
        })?;
    Ok(download::sha256(public.as_bytes()))
}

/// The plan digest of the file at `path`; `None` when it is missing.
pub(crate) fn file_sha256(path: &Path) -> Result<Option<String>, InstallError> {
    match fs::read(path) {
        Ok(bytes) => plan_digest(path, &bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(HostError::Io {
            path: path.to_owned(),
            source,
        }
        .into()),
    }
}

/// The part of a plan file that `apply --plan` reads. The host's memory in bytes is only there to
/// refuse a plan from a zeatend that wrote sizes in MiB.
#[derive(serde::Deserialize)]
struct Reviewed {
    #[expect(dead_code, reason = "read to refuse a plan file of an older zeatend")]
    facts: ReviewedFacts,
    preconditions: Preconditions,
}

/// The part of a plan's `facts` that tells which zeatend wrote it.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewedFacts {
    #[expect(dead_code, reason = "read to refuse a plan file of an older zeatend")]
    memory_bytes: u64,
}

/// The preconditions in a file that `plan --output json` printed.
///
/// # Errors
///
/// When the file cannot be read or is not such a plan.
pub(crate) fn read_reviewed(path: &Path) -> Result<Preconditions, InstallError> {
    let text = fs::read(path).map_err(InstallError::io(path))?;
    parse_reviewed(path, &text)
}

/// The preconditions in `text`, the content of the plan file at `path`.
///
/// # Errors
///
/// When it is not a plan that `plan --output json` printed.
pub(crate) fn parse_reviewed(path: &Path, text: &[u8]) -> Result<Preconditions, InstallError> {
    serde_json::from_slice::<Reviewed>(text)
        .map(|reviewed| reviewed.preconditions)
        .map_err(|e| InstallError::NotPlan {
            path: path.to_owned(),
            reason: e.to_string(),
        })
}

/// Stops when `reviewed` is given and `now`, from the plan made now, does not meet it.
pub(crate) fn check_reviewed(
    reviewed: Option<&Preconditions>,
    now: &Preconditions,
) -> Result<(), InstallError> {
    reviewed.map_or(Ok(()), |reviewed| {
        // A file without its managed header is also absent from the new plan.
        for (path, file) in &reviewed.files {
            if file.leaves.is_none()
                && !now.files.contains_key(path)
                && !fs::symlink_metadata(path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(InstallError::Stale(
                    zeatend_plan::precondition::Stale::File(path.clone()),
                ));
            }
        }
        reviewed.check(now).map_err(InstallError::Stale)
    })
}

/// The install record in `state_dir`, when there is one.
///
/// # Errors
///
/// When the file cannot be read or is not a record.
pub(crate) fn read_record(state_dir: &Path) -> Result<Option<Record>, InstallError> {
    let path = state_dir.join(RECORD_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(HostError::Io { path, source }.into()),
    };
    Record::parse(&text)
        .map(Some)
        .ok_or(InstallError::NotRecord(path))
}

/// Records what was installed in `state_dir`, where the next `plan` reads it.
pub(crate) fn write_record(state_dir: &Path, record: &Record) -> Result<(), InstallError> {
    let json = serde_json::to_string_pretty(record).map_err(|e| InstallError::Serialize {
        what: "install record",
        reason: e.to_string(),
    })?;
    files::write(
        &state_dir.join(RECORD_FILE),
        0o644,
        format!("{json}\n").as_bytes(),
    )?;
    Ok(())
}

/// The paths of `files` whose content on this host differs.
pub(crate) fn changed_files<'a>(files: impl Iterator<Item = &'a HostFile>) -> Vec<String> {
    files
        .filter(|f| fs::read(&f.path).ok().as_deref() != Some(f.content.as_bytes()))
        .map(|f| f.path.clone())
        .collect()
}

/// The preflight checks; a failed one stops `apply` of `run`.
pub(crate) async fn check_host(
    distribution: Distribution,
    role: Role,
    require_encrypted_disk: bool,
    interface: Option<&str>,
    run: &Run,
) -> Result<(), InstallError> {
    let failed = show_checks(distribution, role, require_encrypted_disk, interface).await;
    if !failed.is_empty() {
        telemetry::checks_failed(run.clone(), Command::Apply, &failed);
        return Err(InstallError::HostNotReady);
    }
    Ok(())
}

/// Runs and prints the preflight checks, which only read the host. Returns what failed.
pub(crate) async fn show_checks(
    distribution: Distribution,
    role: Role,
    require_encrypted_disk: bool,
    interface: Option<&str>,
) -> Vec<Finding> {
    let messages = i18n::messages();
    let unit = distribution.layout().unit(role);
    let checks = preflight::run(preflight::Options {
        cluster_running: systemd::is_active(unit).await,
        require_encrypted_disk,
        distribution,
        role,
        interface,
    })
    .await;
    for check in &checks {
        output::note(&messages.check_line(&check.finding));
    }
    checks
        .into_iter()
        .filter(|c| c.status == Status::Fail)
        .map(|c| c.finding)
        .collect()
}

/// Whether the binary at `path` is missing or reports another release than `version`.
pub(crate) async fn binary_outdated(path: &Path, version: &str) -> bool {
    installed_release(path).await.as_deref() != Some(version)
}

/// The release tag that the binary at `path` reports, such as `v1.36.5+k3s1`; `None` when it is
/// missing or reports none.
pub(crate) async fn installed_release(path: &Path) -> Option<String> {
    release_tag(&cmd::version_output(path).await)
}

/// What `install_release` would install: the binary when it is not the planned release, or a
/// missing unit.
fn release_pending(
    root: &Path,
    cluster: &ClusterPlan,
    unit: &str,
    installed: Option<&str>,
) -> Option<String> {
    let binary = Path::new(cluster.distribution.distribution().layout().binary);
    let unit_file = match cluster.distribution {
        Rancher::K3s => format!("/etc/systemd/system/{unit}.service"),
        Rancher::Rke2 => format!("{PREFIX}/lib/systemd/system/{unit}.service"),
    };
    if installed != Some(cluster.version.as_str()) {
        Some(binary.display().to_string())
    } else if !root.join(unit_file.trim_start_matches('/')).is_file() {
        Some(unit_file)
    } else {
        None
    }
}

/// The directory that `fetch_release` downloads the release into.
fn download_dir(cluster: &ClusterPlan) -> PathBuf {
    PathBuf::from(cluster.distribution.distribution().layout().state_dir)
        .join("downloads")
        .join(&cluster.version)
}

/// Installs the release that `fetch_release` downloaded: the binary and, for K3s, the unit
/// `install.sh` writes.
async fn install_release(cluster: &ClusterPlan, server: bool) -> Result<(), InstallError> {
    let distribution = cluster.distribution;
    let layout = distribution.distribution().layout();
    let binary = Path::new(layout.binary);
    let dir = download_dir(cluster);
    let release = dir.join(&cluster.release.file);
    match distribution {
        Rancher::K3s => {
            files::install(&release, binary, 0o755)?;
            let script = cluster
                .install_script
                .as_ref()
                .ok_or(InstallError::NoInstallScript)?;
            let role = if server { "server" } else { "agent" };
            let script = dir.join(&script.file);
            cmd::run_with(
                "sh",
                &[&script.to_string_lossy(), role],
                &[
                    ("INSTALL_K3S_SKIP_DOWNLOAD", "true"),
                    ("INSTALL_K3S_SKIP_ENABLE", "true"),
                    ("INSTALL_K3S_SKIP_START", "true"),
                    ("INSTALL_K3S_SKIP_SELINUX_RPM", "true"),
                ],
                None,
            )
            .await?;
        }
        Rancher::Rke2 => {
            archive::unpack_tar_gz(&release, Path::new(PREFIX))?;
        }
    }
    systemd::daemon_reload().await?;
    Ok(())
}

/// What `install_cluster` installs: a first server, a joining server or an agent.
pub(crate) struct ClusterInstall<'a> {
    pub(crate) cluster: &'a ClusterPlan,
    pub(crate) files: &'a [HostFile],
    /// Files of registry and proxy settings that zeatend wrote before and removes now.
    pub(crate) removed: &'a [String],
    /// A server runs the control plane; an RKE2 server runs etcd as the `etcd` user.
    pub(crate) server: bool,
}

impl ClusterInstall<'_> {
    pub(crate) const fn unit(&self) -> &'static str {
        let role = if self.server {
            Role::Server
        } else {
            Role::Worker
        };
        self.cluster.distribution.distribution().layout().unit(role)
    }
}

/// Check for installer side effects only when the plan would run the installer.
pub(crate) fn planned_release(
    cluster: &ClusterPlan,
    unit: &str,
    installed: Option<&str>,
    findings: &mut Vec<Check>,
) -> Option<String> {
    let pending = release_pending(Path::new("/"), cluster, unit, installed)?;
    if cluster.distribution == Rancher::K3s {
        findings.extend(environment_warning(Path::new("/etc/systemd/system"), unit));
    }
    Some(pending)
}

fn environment_warning(dir: &Path, unit: &str) -> Option<Check> {
    let path = dir.join(format!("{unit}.service.env"));
    let metadata = fs::metadata(&path).ok()?;
    (metadata.is_file() && metadata.len() > 0).then(|| {
        Finding::ServiceEnvironmentReplaced {
            path: path.display().to_string(),
        }
        .into()
    })
}

/// Installs K3s or RKE2 and starts it, or restarts it when files change, in the
/// steps from [`Step::Download`] to [`Step::StartService`]. Returns whether it started or
/// restarted the unit.
pub(crate) async fn install_cluster(
    install: &ClusterInstall<'_>,
    steps: &mut Steps,
) -> Result<bool, InstallError> {
    let cluster = install.cluster;
    let distribution = cluster.distribution;
    let unit = install.unit();
    let installed = installed_release(Path::new(distribution.distribution().layout().binary)).await;
    let release = release_pending(Path::new("/"), cluster, unit, installed.as_deref()).is_some();

    steps.start(Step::Download)?;
    output::note(&format!(
        "{} {} ({unit})",
        distribution.distribution().title(),
        cluster.version
    ));
    if release {
        fetch_release(cluster, &download_dir(cluster)).await?;
    }

    steps.start(Step::WriteFiles)?;
    let converge = Converge {
        unit,
        state_dir: distribution.distribution().layout().state_dir,
        files: install.files,
        removed: install.removed,
        changed: release,
    };
    let changed = converge.write_files().await?;

    steps.start(Step::PrepareHost)?;
    load_apparmor_profile(install.files.iter()).await?;
    load_sysctl(install.files.iter()).await?;
    match distribution {
        Rancher::Rke2 if install.server && !cmd::succeeds("id", &["etcd"]).await => {
            let (program, args) = ETCD_USER;
            cmd::run(program, args, None).await?;
        }
        Rancher::K3s if install.server => {
            files::make_dir(Path::new(k3s::AUDIT_LOG_DIR), 0o700)?;
        }
        Rancher::K3s | Rancher::Rke2 => {}
    }

    steps.start(Step::InstallRelease)?;
    if release {
        install_release(cluster, install.server).await?;
    }

    steps.start(Step::StartService)?;
    converge.start(changed).await
}

/// What [`Converge`] writes and starts.
pub(crate) struct Converge<'a> {
    pub(crate) unit: &'static str,
    /// Where it records that a restart is owed.
    pub(crate) state_dir: &'static str,
    pub(crate) files: &'a [HostFile],
    /// Files of registry and proxy settings that zeatend wrote before and removes now.
    pub(crate) removed: &'a [String],
    /// The release or something the caller wrote already needs a restart.
    pub(crate) changed: bool,
}

impl Converge<'_> {
    /// Writes the files, and reloads systemd when something changed. Returns whether something
    /// changed; then it records that a restart is owed until [`Self::start`] restarts the unit.
    pub(crate) async fn write_files(&self) -> Result<bool, InstallError> {
        let changed = self.changed
            || restart_owed(self.state_dir)
            || !self.removed.is_empty()
            || !changed_files(self.files.iter()).is_empty();
        if changed {
            owe_restart(self.state_dir)?;
        }
        crate::registry::remove(self.removed)?;
        for file in self.files {
            files::write(Path::new(&file.path), file.mode, file.content.as_bytes())?;
        }
        if changed {
            // A unit or a drop-in, such as the one with `GOMEMLIMIT`, takes effect after a reload.
            systemd::daemon_reload().await?;
        }
        Ok(changed)
    }

    /// Starts the unit, or restarts it when `changed`. Returns whether it started or restarted
    /// the unit.
    pub(crate) async fn start(&self, changed: bool) -> Result<bool, InstallError> {
        let unit = self.unit;
        if systemd::is_active(unit).await {
            // The K3s installer disables the old unit even when it keeps running.
            if !systemd::is_enabled(unit).await {
                systemd::enable(unit).await?;
            }
            if !changed {
                return Ok(false);
            }
            output::note(&(i18n::messages().restarting_unit)(unit));
            systemd::restart(unit).await?;
        } else {
            output::note(&(i18n::messages().starting_unit)(unit));
            systemd::enable_now(unit).await?;
        }
        restarted(self.state_dir)?;
        Ok(true)
    }
}

/// Loads the `AppArmor` profile among `files`, so containerd finds it loaded and keeps it.
pub(crate) async fn load_apparmor_profile<'a>(
    mut files: impl Iterator<Item = &'a HostFile>,
) -> Result<(), InstallError> {
    if files.any(|f| f.path == APPARMOR_PROFILE) {
        cmd::run("apparmor_parser", &["--replace", APPARMOR_PROFILE], None).await?;
    }
    Ok(())
}

/// Loads the kernel parameters among `files` now; `systemd-sysctl` loads them at boot.
pub(crate) async fn load_sysctl<'a>(
    files: impl Iterator<Item = &'a HostFile>,
) -> Result<(), InstallError> {
    for file in files.filter(|f| f.path.starts_with("/etc/sysctl.d/")) {
        cmd::run(
            "sysctl",
            &["--quiet", &format!("--load={}", file.path)],
            None,
        )
        .await?;
    }
    Ok(())
}

/// Downloads the release into `dir` and its image archives into the image directory, and checks
/// each against its pinned digest or, for a release that is not pinned, the release's list.
async fn fetch_release(cluster: &ClusterPlan, dir: &Path) -> Result<(), InstallError> {
    let agent = download::agent(cluster.proxy.as_ref(), &[]);
    let images = cluster.distribution.paths().images_dir;
    let mut list = None;
    for d in cluster.downloads() {
        let dest = if cluster.images.contains(d) {
            Path::new(images).join(&d.file)
        } else {
            dir.join(&d.file)
        };
        output::note(&d.url);
        let actual = download::fetch(
            &agent,
            &d.url,
            &dest,
            d.sha256.as_deref(),
            &mut output::Meter,
        )
        .await?;
        if cluster.checksums.as_ref() == Some(d) {
            list = Some(fs::read_to_string(&dest).map_err(InstallError::io(&dest))?);
        } else if let (None, Some(list)) = (&d.sha256, &list) {
            download::check_against_list(list, &dest, &actual)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use zeatend_plan::precondition::Stale;

    use super::*;

    #[tokio::test]
    async fn an_active_server_still_waits_for_its_node() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("kubectl");
        let script = r#"#!/bin/sh
case "$2 $3" in
    "get --raw=/readyz") echo ok ;;
    "get node") echo "$4" > "${1#--kubeconfig=}"; cat "$0.json" ;;
    *) exit 1 ;;
esac
"#;
        files::write(&binary, 0o755, script.as_bytes()).unwrap();
        fs::write(
            binary.with_extension("json"),
            include_bytes!("../fixtures/node.json"),
        )
        .unwrap();
        let queried = dir.path().join("queried");
        let kubectl = Kubectl::new(binary, &queried);
        let waiting = wait_server_ready(&kubectl, "k3s-1", None);
        tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fs::read_to_string(queried).unwrap(), "k3s-1\n");
    }

    #[tokio::test]
    async fn a_missing_binary_is_outdated() {
        let dir = tempfile::tempdir().unwrap();
        assert!(binary_outdated(&dir.path().join("kubesolo"), "v1.0.0").await);
    }

    #[test]
    fn the_record_is_the_one_that_last_applied() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_record(dir.path()).unwrap(), None);
        let record = Record::new(Rancher::K3s.into(), "v1.0.0+k3s1");
        write_record(dir.path(), &record).unwrap();
        assert_eq!(read_record(dir.path()).unwrap(), Some(record));
        fs::write(dir.path().join(RECORD_FILE), "{}").unwrap();
        let error = read_record(dir.path()).unwrap_err().to_string();
        assert!(error.contains("not an install record"), "{error}");
    }

    #[tokio::test]
    async fn a_retry_keeps_the_binary_and_updates_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("k3s");
        let old = Record::new(Distribution::K3s, "v1.36.5+k3s1");
        write_record(dir.path(), &old).unwrap();
        files::write(
            &binary,
            0o755,
            b"#!/bin/sh\necho 'k3s version v1.36.6+k3s1'\n",
        )
        .unwrap();
        let mut facts = test_facts();
        facts.record = read_record(dir.path()).unwrap();
        facts.installed = installed_release(&binary).await;
        let config = Config::parse("version: v1.36.6+k3s1").unwrap();
        let retry = plan::plan(&config, &facts).unwrap();
        let record = Record::new(retry.distribution, retry.release.version());
        let checks =
            preconditions(&[], &[], facts.installed, facts.record.as_ref(), &record).unwrap();
        assert_eq!(checks.release.found, checks.release.leaves);
        assert_eq!(checks.record.found, Some((&old).into()));
        assert_eq!(checks.record.leaves, Some((&record).into()));
        write_record(dir.path(), &record).unwrap();
        assert_eq!(read_record(dir.path()).unwrap(), Some(record));
    }

    #[test]
    fn a_restart_stays_owed_until_the_service_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let state = state.to_str().unwrap();
        assert!(!restart_owed(state));
        owe_restart(state).unwrap();
        // An apply that stops here leaves the marker for the next run.
        assert!(restart_owed(state));
        restarted(state).unwrap();
        assert!(!restart_owed(state));
        restarted(state).unwrap();
    }

    #[test]
    fn rke2_needs_the_packaged_unit_for_each_role() {
        let config = Config::parse("distribution: rke2").unwrap();
        let plan = plan::plan(&config, &test_facts()).unwrap();
        let Release::Cluster(cluster) = plan.release else {
            unreachable!()
        };
        let dir = tempfile::tempdir().unwrap();
        for unit in ["rke2-server", "rke2-agent"] {
            let pending = |version| release_pending(dir.path(), &cluster, unit, version);
            let path = format!("usr/local/lib/systemd/system/{unit}.service");
            assert_eq!(pending(Some(&cluster.version)), Some(format!("/{path}")));
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "[Unit]").unwrap();
            assert_eq!(pending(Some(&cluster.version)), None);
            assert_eq!(pending(None).as_deref(), Some("/usr/local/bin/rke2"));
        }
    }

    #[test]
    fn a_reviewed_removal_accepts_only_the_original_or_absent_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("zeatend-proxy.env");
        fs::write(&file, zeatend_plan::registry::HEADER).unwrap();
        let record = Record::new(Distribution::K3s, "v1.36.5+k3s1");
        let removed = [file.display().to_string()];
        let reviewed = preconditions(&[], &removed, None, None, &record).unwrap();
        check_reviewed(Some(&reviewed), &reviewed).unwrap();
        fs::write(&file, format!("{}edited", zeatend_plan::registry::HEADER)).unwrap();
        let edited = preconditions(&[], &removed, None, None, &record).unwrap();
        assert!(matches!(
            check_reviewed(Some(&reviewed), &edited),
            Err(InstallError::Stale(Stale::File(_)))
        ));
        fs::write(&file, "edited").unwrap();
        let now = preconditions(&[], &[], None, None, &record).unwrap();
        assert!(check_reviewed(Some(&reviewed), &now).is_err());
        fs::remove_file(file).unwrap();
        check_reviewed(Some(&reviewed), &now).unwrap();
    }

    #[test]
    fn registry_digests_ignore_only_passwords() {
        for distribution in [
            Distribution::K3s,
            Distribution::Rke2,
            Distribution::KubeSolo,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let record = Record::new(distribution, distribution.pinned_version());
            let digest = |user: &str, password: &str| {
                let mut facts = test_facts();
                facts.registry_passwords.insert(
                    "r.example.com".into(),
                    zeatend_plan::registry::Password(password.to_owned()),
                );
                let config = Config::parse(&format!(
                    "distribution: {}\nregistryHosts:\n  r.example.com:\n    username: {user}\n    passwordFile: /etc/zeatend/pw",
                    distribution.id()
                )).unwrap();
                let mut file = plan::plan(&config, &facts)
                    .unwrap()
                    .host_files
                    .into_iter()
                    .find(|f| f.path.ends_with("registries.yaml") || f.path.ends_with("hosts.toml"))
                    .unwrap();
                file.path = dir
                    .path()
                    .join(Path::new(&file.path).file_name().unwrap())
                    .display()
                    .to_string();
                fs::write(&file.path, &file.content).unwrap();
                let files = [file];
                let result = preconditions(&files, &[], None, None, &record).unwrap();
                let change = &result.files[&files[0].path];
                let removal = preconditions(
                    &[],
                    std::slice::from_ref(&files[0].path),
                    None,
                    None,
                    &record,
                )
                .unwrap();
                assert_eq!(removal.files[&files[0].path].found, change.found);
                assert_eq!(change.found, change.leaves);
                assert!(change.found.is_some());
                change.clone()
            };
            let first = digest("robot", "one");
            assert_eq!(first, digest("robot", "two\nlines"));
            assert_ne!(first, digest("other", "one"));
        }
    }

    fn test_facts() -> plan::Facts {
        plan::Facts {
            arch: "amd64".to_owned(),
            hostname: "vps-1".to_owned(),
            node_name: None,
            host_hex: "a1b2c3".to_owned(),
            memory_bytes: 8192 << 20,
            node_ips: Vec::new(),
            external_ips: Vec::new(),
            record: None,
            installed: None,
            kubernetes: None,
            apparmor_restricts_unconfined: false,
            inotify_max_user_watches: 0,
            service_family: None,
            k3s_own_network: false,
            longhorn: None,
            registry_files: Vec::new(),
            registry_passwords: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn a_reviewed_plan_applies_until_a_file_it_writes_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        fs::write(&path, "old").unwrap();
        let files = [HostFile {
            path: path.display().to_string(),
            mode: 0o600,
            content: "new".to_owned(),
        }];
        let record = Record::new(Rancher::K3s.into(), "v1.37.2+k3s1");
        let facts = test_facts();
        let mut plan = plan::plan(&Config::parse("{}").unwrap(), &facts).unwrap();
        plan.preconditions = preconditions(&files, &[], None, None, &record).unwrap();
        let plan_file = dir.path().join("plan.json");
        fs::write(&plan_file, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
        let reviewed = read_reviewed(&plan_file).unwrap();
        assert_eq!(reviewed, plan.preconditions);

        let now = preconditions(&files, &[], None, None, &record).unwrap();
        check_reviewed(Some(&reviewed), &now).unwrap();

        fs::write(&path, "edited").unwrap();
        let now = preconditions(&files, &[], None, None, &record).unwrap();
        assert!(matches!(
            check_reviewed(Some(&reviewed), &now),
            Err(InstallError::Stale(Stale::File(changed))) if changed == files[0].path
        ));
        check_reviewed(None, &now).unwrap();

        fs::write(&plan_file, "{}").unwrap();
        assert!(matches!(
            read_reviewed(&plan_file),
            Err(InstallError::NotPlan { .. })
        ));

        let older = serde_json::to_string(&plan)
            .unwrap()
            .replace("\"memoryBytes\"", "\"memoryMib\"");
        fs::write(&plan_file, older).unwrap();
        let Err(refused) = read_reviewed(&plan_file) else {
            panic!("a plan file with sizes in MiB was accepted");
        };
        assert!(
            refused.to_string().contains("zeatend plan --output json"),
            "{refused}"
        );
    }

    #[test]
    fn warn_only_about_the_nonempty_installer_file_without_disclosing_its_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k3s.service.env");
        let warning = || environment_warning(dir.path(), "k3s");
        fs::write(dir.path().join("snapshots.env"), "PRIVATE=sentinel").unwrap();
        assert_eq!(warning(), None);
        fs::write(&path, "").unwrap();
        assert_eq!(warning(), None);
        fs::write(&path, "PRIVATE=sentinel").unwrap();
        assert_eq!(environment_warning(dir.path(), "k3s-agent"), None);
        assert_eq!(
            serde_json::to_value(warning()).unwrap(),
            serde_json::json!({
                "name": "service", "status": "warn",
                "code": "service.environmentReplaced", "path": path
            })
        );
    }

    #[test]
    fn changed_files_are_the_ones_whose_content_differs() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, content: &str| HostFile {
            path: dir.path().join(name).display().to_string(),
            mode: 0o600,
            content: content.to_owned(),
        };
        fs::write(dir.path().join("same"), "a").unwrap();
        fs::write(dir.path().join("other"), "old").unwrap();
        let planned = [
            file("same", "a"),
            file("other", "new"),
            file("missing", "x"),
        ];
        assert_eq!(
            changed_files(planned.iter()),
            vec![planned[1].path.clone(), planned[2].path.clone()]
        );
    }
}
