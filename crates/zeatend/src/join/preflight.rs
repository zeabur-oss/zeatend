//! A new machine has no Kubernetes credentials. Use the inventory from node add.
//! A machine with a kubelet can also prove membership against the live API.

use std::path::Path;

use k8s_openapi::List;
use k8s_openapi::api::core::v1::Node;
use serde::Serialize;
use zeatend_host::preflight;
use zeatend_plan::cluster::Distribution;
use zeatend_plan::config::{JoinConfig, Role};
use zeatend_plan::finding::{Check, Finding, Status, Topic};
use zeatend_plan::join::JoinFacts;
use zeatend_plan::longhorn;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Membership {
    New,
    Joined,
    Unverified,
}

#[derive(Serialize)]
pub(super) struct ResultLine {
    name: Topic,
    pub(super) status: Status,
    pub(super) detail: String,
    pub(super) fix: &'static str,
}

fn line(name: Topic, status: Status, detail: impl Into<String>, fix: &'static str) -> ResultLine {
    ResultLine {
        name,
        status,
        detail: detail.into(),
        fix: if status == Status::Pass { "" } else { fix },
    }
}

pub(super) fn describe(check: &Check) -> ResultLine {
    let fix = match check.name {
        Topic::Service if matches!(check.finding, Finding::ServiceEnvironmentReplaced { .. }) => {
            "Use a separate EnvironmentFile in a systemd drop-in before applying."
        }
        Topic::Root => "Run zeatend as root.",
        Topic::Systemd => "Use a host booted with systemd.",
        Topic::Swap => "Disable swap on the joining host.",
        Topic::Time => "Enable clock synchronization.",
        Topic::Ports => "Free the listed ports on the joining host.",
        Topic::Server | Topic::Firewall => {
            "Check the server address, routing and firewall between nodes."
        }
        Topic::DiskSpace => "Free space on the data volume.",
        Topic::DiskEncryption => "Use encrypted storage for the listed paths.",
        Topic::OtherKubernetes => {
            "Use a clean host or verify the existing cluster before uninstalling anything."
        }
        Topic::NetworkInterface => "Choose an interface with a reachable node address.",
        Topic::Release => REFRESH,
        Topic::Storage => "Review the storage requirements before adding workloads.",
        Topic::Iptables => "Check iptables-save and the host firewall rules.",
        Topic::Localhost => crate::i18n::messages().localhost_fix,
        Topic::DnsSearch => "Check the search domains in /etc/resolv.conf.",
        Topic::HighAvailability => "Plan an odd number of etcd members.",
        Topic::NodeName => "Choose a unique host.nodeName.",
        Topic::CrashKernel
        | Topic::Docker
        | Topic::Service
        | Topic::Api
        | Topic::InstallRecord
        | Topic::Nodes
        | Topic::KubeletReserves
        | Topic::SecretsEncryption
        | Topic::Gomemlimit
        | Topic::Memory
        | Topic::Downloads
        | Topic::Mirrors => "Review the finding and run zeatend doctor on this host.",
    };
    let status = if matches!(check.finding, Finding::OthersFound { .. }) {
        Status::Fail
    } else {
        check.status
    };
    line(
        check.name,
        status,
        (crate::i18n::ENGLISH.finding)(&check.finding),
        fix,
    )
}

const REFRESH: &str =
    "Generate a fresh join configuration with zeatend node add on the intended server.";

fn same_machine(node: &Node, name: &str, machine: &str) -> bool {
    !machine.is_empty()
        && node.metadata.name.as_deref() == Some(name)
        && node
            .status
            .as_ref()
            .and_then(|s| s.node_info.as_ref())
            .is_some_and(|info| info.machine_id == machine)
}

fn member(nodes: &[Node], name: &str, machine: &str, anchors: &[String]) -> bool {
    nodes.iter().any(|n| {
        n.metadata
            .uid
            .as_ref()
            .is_some_and(|uid| anchors.contains(uid))
    }) && nodes.iter().any(|n| same_machine(n, name, machine))
}

async fn joined(config: &JoinConfig, facts: &JoinFacts, token: &str) -> bool {
    let (Ok(d), Some(name)) = (config.rancher(), &facts.facts.node_name) else {
        return false;
    };
    let Ok(machine) = std::fs::read_to_string("/etc/machine-id") else {
        return false;
    };
    if config.join.role == Role::Server
        && let Some(snapshot) = &config.join.cluster
    {
        return zeatend_host::kubectl::Kubectl::admin(config.distribution)
            .raw::<List<Node>>("/api/v1/nodes")
            .await
            .is_ok_and(|nodes| member(&nodes.items, name, machine.trim(), &snapshot.node_uids));
    }

    // The Node authorizer only permits the kubelet to get its own Node. Bind that
    // identity to the server and credentials installed by the original join.
    let Ok(expected) = d.join_file(&config.join.server) else {
        return false;
    };
    std::fs::read_to_string(expected.path).is_ok_and(|saved| saved == expected.content)
        && std::fs::read_to_string(d.paths().join_token_file).is_ok_and(|old| old.trim() == token)
        && super::own_kubectl(d)
            .get::<Node>("node", name, None)
            .await
            .is_ok_and(|node| node.is_some_and(|n| same_machine(&n, name, machine.trim())))
}

fn cluster_checks(config: &JoinConfig, joined: bool, checks: &mut Vec<ResultLine>) {
    let Some(snapshot) = &config.join.cluster else {
        checks.push(line(
            Topic::Release,
            if !joined
                && config.join.role == Role::Server
                && config.distribution == Distribution::K3s
            {
                Status::Fail
            } else {
                Status::Warn
            },
            "No server inventory in this configuration.",
            REFRESH,
        ));
        return;
    };
    let version = config
        .version
        .as_deref()
        .unwrap_or_else(|| config.distribution.pinned_version());
    let matches =
        snapshot.distribution == config.distribution && (joined || snapshot.version == version);
    checks.push(line(
        Topic::Release,
        if matches { Status::Pass } else { Status::Fail },
        format!(
            "At node add the server ran {} {}.",
            snapshot.distribution.title(),
            snapshot.version
        ),
        REFRESH,
    ));
    let allowed = match snapshot.distribution {
        Distribution::KubeSolo => false,
        Distribution::K3s => config.join.role == Role::Worker || snapshot.etcd,
        Distribution::Rke2 => true,
    };
    checks.push(line(
        Topic::HighAvailability,
        if allowed { Status::Pass } else { Status::Fail },
        format!("Requested {} on {} (etcd: {}).", config.join.role.as_str(), snapshot.distribution.title(), snapshot.etcd),
        "KubeSolo takes no nodes. For K3s choose a worker or enable embedded etcd on the first server.",
    ));
}

/// Only a join started by apply can leave resumable files. Never store credentials here.
pub(super) const PENDING: &str = "pending-join.sha256";

pub(super) fn fingerprint(config: &JoinConfig, token: &str) -> Result<String, super::InstallError> {
    let input =
        serde_json::to_vec(&(config, token)).map_err(|e| super::InstallError::Serialize {
            what: "pending join",
            reason: e.to_string(),
        })?;
    Ok(zeatend_host::download::sha256(&input))
}

fn resumable(config: &JoinConfig, token: &str, root: &Path) -> bool {
    let Ok(distribution) = config.rancher() else {
        return false;
    };
    let layout = config.distribution.layout();
    let at = |path: &str| root.join(path.trim_start_matches('/'));
    // A kubelet or server that has acquired credentials must prove live membership.
    if [
        layout.kubelet_cert,
        layout.admin_kubeconfig,
        distribution.paths().kubelet_kubeconfig,
    ]
    .iter()
    .any(|path| at(path).try_exists().unwrap_or(true))
    {
        return false;
    }
    let marker = at(layout.state_dir).join(PENDING);
    std::fs::read_to_string(marker)
        .is_ok_and(|saved| fingerprint(config, token).is_ok_and(|current| saved == current))
}

pub(super) async fn run(
    config: &JoinConfig,
    facts: &JoinFacts,
    token: &str,
) -> (Membership, Vec<ResultLine>) {
    let host = preflight::run(preflight::Options {
        cluster_running: facts.unit_running,
        distribution: config.distribution,
        role: config.join.role,
        require_encrypted_disk: config.host.require_encrypted_disk,
        interface: config.network.interface.as_deref(),
    })
    .await;
    let mut checks: Vec<_> = host.iter().map(describe).collect();
    let layout = config.distribution.layout();
    let installed = facts.unit_running
        || facts.facts.node_name.is_some()
        || facts.facts.record.is_some()
        || [layout.binary, layout.config_dir, layout.data_dir]
            .iter()
            .any(|path| Path::new(path).exists());
    let joined = installed && joined(config, facts, token).await;
    let (membership, status, detail) = if joined && facts.unit_running {
        (
            Membership::Joined,
            Status::Pass,
            "Already joined to this cluster",
        )
    } else if joined {
        (
            Membership::Joined,
            Status::Fail,
            "Already joined, but the requested service is not running",
        )
    } else if installed
        && !facts.unit_running
        && facts.facts.record.is_none()
        && resumable(config, token, Path::new("/"))
    {
        (Membership::New, Status::Pass, "Resume the unfinished join")
    } else if installed {
        (
            Membership::Unverified,
            Status::Fail,
            "Existing installation. Cannot verify membership and role",
        )
    } else {
        (Membership::New, Status::Pass, "New host")
    };
    checks.push(line(
        Topic::Nodes,
        status,
        format!("{detail} ({}).", config.distribution.title()),
        "Check the installed service, node identity and cluster. Use a clean host for a new node.",
    ));
    cluster_checks(config, joined, &mut checks);
    let name = config
        .host
        .node_name
        .as_ref()
        .or(facts.facts.node_name.as_ref())
        .unwrap_or(&facts.facts.hostname);
    let listed = config.join.node_names.contains(&name.to_ascii_lowercase());
    let in_use = !joined && listed;
    let status = if !in_use {
        Status::Pass
    } else if config.host.node_name.is_some() {
        Status::Fail
    } else {
        Status::Warn
    };
    checks.push(line(
        Topic::NodeName,
        status,
        format!("Node name {name} in server inventory: {listed}."),
        "Set host.nodeName to an unused name or let zeatend generate one.",
    ));
    if let Some(state) = &facts.facts.longhorn {
        checks.push(storage(state));
    }
    (membership, checks)
}

fn storage(state: &longhorn::HostState) -> ResultLine {
    let needs = longhorn::needs(state);
    if needs.is_empty() {
        return describe(&Finding::LonghornReady.into());
    }
    let mut result = describe(&Finding::LonghornMissing { needs }.into());
    if longhorn::prepare(state).is_ok() {
        result.status = Status::Warn;
        result.fix = "Review the Longhorn steps. Apply prepares these prerequisites.";
    } else {
        result.fix =
            "Install the missing Longhorn packages manually or use a host with apt or dnf.";
    }
    result
}

pub(super) fn plan_error(error: &super::InstallError) -> ResultLine {
    line(
        Topic::Server,
        Status::Fail,
        error.to_string(),
        "Correct the reported problem and run zeatend plan again.",
    )
}

#[cfg(test)]
mod tests {
    use zeatend_plan::config::JoinCluster;

    use super::*;

    #[test]
    fn the_localhost_fix_names_the_ipv6_mapping() {
        let check = Finding::LocalhostIpv4.into();
        assert!(describe(&check).fix.contains("::1 localhost"));
        for lang in crate::i18n::Lang::ALL {
            assert!(lang.messages().localhost_fix.contains("::1 localhost"));
            assert!((lang.messages().finding)(&check.finding).contains("::1 localhost"));
        }
    }

    #[test]
    fn only_the_same_unfinished_join_can_resume_before_credentials_exist() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let mut config = JoinConfig::parse("distribution: k3s\njoin: {server: 'https://example.org:6443', role: server, tokenFile: /etc/zeatend/join-token}").unwrap();
        let layout = config.distribution.layout();
        let at = |path: &str| root.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(at(layout.data_dir)).unwrap();
        assert!(!resumable(&config, "example", root));
        let marker = at(layout.state_dir).join(PENDING);
        zeatend_host::files::write(
            &marker,
            0o600,
            fingerprint(&config, "example").unwrap().as_bytes(),
        )
        .unwrap();
        assert!(resumable(&config, "example", root));
        assert!(!resumable(&config, "new-token", root));
        config.join.role = Role::Worker;
        assert!(!resumable(&config, "example", root));
        config.join.role = Role::Server;
        zeatend_host::files::write(&at(layout.kubelet_cert), 0o600, b"existing").unwrap();
        assert!(!resumable(&config, "example", root));
    }

    #[test]
    fn membership_requires_the_same_cluster_and_machine() {
        let mut node: Node =
            serde_json::from_str(include_str!("../../fixtures/node.json")).unwrap();
        node.metadata.name = Some("worker".into());
        node.metadata.uid = Some("uid".into());
        let nodes = [node];
        let anchors = ["uid".into()];
        assert!(member(&nodes, "worker", "6a1f", &anchors));
        assert!(!member(&nodes, "worker", "6a1f", &["another".into()]));
        assert!(!member(&nodes, "worker", "other", &anchors));
        assert!(!member(&nodes, "other", "6a1f", &anchors));
    }

    #[test]
    fn role_and_release_blockers_are_reported_together() {
        let mut config = JoinConfig::parse("distribution: k3s\njoin: {server: 'https://example.org:6443', role: server, tokenFile: /etc/zeatend/join-token}").unwrap();
        config.join.cluster = Some(JoinCluster {
            distribution: Distribution::K3s,
            version: "v1.32.0+k3s1".into(),
            etcd: false,
            node_uids: vec![],
        });
        let mut checks = Vec::new();
        cluster_checks(&config, false, &mut checks);
        assert_eq!(checks.len(), 2);
        assert!(
            checks
                .iter()
                .all(|c| c.status == Status::Fail && !c.fix.is_empty())
        );
        config.join.role = Role::Worker;
        checks.clear();
        cluster_checks(&config, true, &mut checks);
        assert!(checks.iter().all(|c| c.status == Status::Pass));
        config.join.cluster.as_mut().unwrap().distribution = Distribution::KubeSolo;
        checks.clear();
        cluster_checks(&config, false, &mut checks);
        assert!(checks.iter().all(|c| c.status == Status::Fail));
    }

    #[test]
    fn only_packages_that_apply_cannot_install_block_the_join() {
        let mut state = longhorn::HostState {
            missing_packages: longhorn::PACKAGES.to_vec(),
            ..longhorn::HostState::default()
        };
        assert_eq!(storage(&state).status, Status::Fail);
        state.package_manager = Some(longhorn::PackageManager::Apt);
        assert_eq!(storage(&state).status, Status::Warn);
    }

    #[test]
    fn failed_plan_still_has_a_json_report() {
        let checks = [describe(&Finding::RootNo.into())];
        let report = super::super::Report {
            plan: None,
            membership: Membership::New,
            preflight: &checks,
        };
        assert_eq!(
            serde_json::to_value(report).unwrap(),
            serde_json::json!({
                "membership": "new",
                "preflight": [{"name":"root", "status":"fail", "detail": (crate::i18n::ENGLISH.finding)(&Finding::RootNo), "fix":"Run zeatend as root."}]
            })
        );
    }
}
