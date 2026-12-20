//! `doctor`: checks this host and the cluster on it, and exits as a monitoring plugin does
//! (<https://www.monitoring-plugins.org/doc/guidelines.html#AEN78>): 0 when all is well, 1 for a
//! warning, 2 for something critical and 3 when the checks cannot run.
//!
//! The host checks are those of `apply`. The cluster checks read the service, the API server,
//! the install record, the nodes, the memory each kubelet keeps from pods, on a K3s server the
//! `GOMEMLIMIT` of `k3s server` and, on a K3s or RKE2 server, the encryption of Secrets. A worker
//! has no admin kubeconfig, so it reads its own node only, with the kubelet's credentials.

pub(crate) mod worker;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use k8s_openapi::List;
use k8s_openapi::api::core::v1;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use zeatend_host::kubectl::Kubectl;
use zeatend_host::{HostError, download, facts, longhorn, preflight, systemd};
use zeatend_plan::cluster::{Distribution, Rancher};
use zeatend_plan::config::{Document, Role};
use zeatend_plan::finding::{Check, Finding, Kept, Status};
use zeatend_plan::longhorn::HostState;
use zeatend_plan::plan;
use zeatend_plan::record::{RECORD_FILE, Record, Writer, check_zeatend_version};
use zeatend_plan::registry::{self, Proxy, RegistryHost};
use zeatend_plan::tuning::{GoMemory, MemoryPreset, OS_IDLE_BYTES};
use zeatend_plan::uninstall::{self, Node};

use crate::failure::{Failure, Kind};
use crate::{InstallError, OutputFormat, i18n, join, load, output};

/// How long the API server has to answer `/readyz`.
const API_TIMEOUT: Duration = Duration::from_secs(30);

/// What `doctor --output json` prints.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    /// The worst status of the checks.
    status: Status,
    /// The exit code of `doctor`.
    exit_code: u8,
    /// Each check, with its text in English.
    checks: Vec<ReportCheck<'a>>,
}

/// A check with the line of text that says what to do.
#[derive(Debug, Serialize)]
struct ReportCheck<'a> {
    #[serde(flatten)]
    check: &'a Check,
    message: String,
}

impl<'a> Report<'a> {
    fn new(checks: &'a [Check]) -> Self {
        Self {
            status: worst(checks),
            exit_code: exit_code(checks),
            checks: checks
                .iter()
                .map(|check| ReportCheck {
                    check,
                    message: (i18n::ENGLISH.finding)(&check.finding),
                })
                .collect(),
        }
    }
}

/// Reports that the checks cannot run, in `format`.
fn cannot_check(format: OutputFormat, detail: &str) -> ExitCode {
    match format {
        OutputFormat::Text => {
            output::line(detail);
            ExitCode::from(Kind::CannotCheck.exit_code())
        }
        OutputFormat::Json => Failure::new(Kind::CannotCheck, detail)
            .then("zeatend guide check")
            .report(format),
    }
}

pub(crate) async fn run(config: &Path, format: OutputFormat, target: Option<&str>) -> ExitCode {
    if !preflight::is_root() {
        return cannot_check(format, i18n::messages().doctor_needs_root);
    }
    if let Some(target) = target {
        let Some(node) = uninstall::detect(|path| crate::uninstall::exists(Path::new("/"), path))
            .into_iter()
            .find(|n| n.role == Role::Server && n.distribution.rancher().is_some())
        else {
            return cannot_check(format, "Run doctor --node on a K3s or RKE2 server.");
        };
        return report(&worker::verify(node.distribution, target).await, format);
    }
    let (require_encrypted_disk, storage, interface, network) =
        match load::document_or_defaults(config) {
            Ok((Document::Install(config), _)) => (
                config.host.require_encrypted_disk,
                config.storage,
                config.network.interface,
                Network {
                    distribution: config.distribution,
                    version: config.version,
                    mirrors: config.registry_mirrors,
                    hosts: config.registry_hosts,
                    proxy: config.proxy,
                },
            ),
            Ok((Document::Join(config), _)) => (
                config.host.require_encrypted_disk,
                config.storage,
                config.network.interface,
                Network {
                    distribution: config.distribution,
                    version: config.version,
                    mirrors: config.registry_mirrors,
                    hosts: config.registry_hosts,
                    proxy: config.proxy,
                },
            ),
            Err(error) => {
                return cannot_check(
                    format,
                    &format!("{config}: {error}", config = config.display()),
                );
            }
        };
    let root = Path::new("/");
    let installed = uninstall::detect(|path| crate::uninstall::exists(root, path))
        .first()
        .copied();
    let mut checks = match installed {
        None => vec![Finding::NotInstalled.into()],
        Some(node) => {
            let mut checks = preflight::run(preflight::Options {
                cluster_running: true,
                require_encrypted_disk,
                distribution: node.distribution,
                role: node.role,
                interface: interface.as_deref(),
            })
            .await;
            checks.extend(cluster(node).await.into_iter().map(Check::from));
            checks
        }
    };
    if storage.longhorn {
        checks.push(longhorn_check(&longhorn::read().await).into());
    }
    checks.extend(
        network
            .check(installed.is_none())
            .await
            .into_iter()
            .map(Check::from),
    );
    report(&checks, format)
}

fn report(checks: &[Check], format: OutputFormat) -> ExitCode {
    match format {
        OutputFormat::Text => {
            let messages = i18n::messages();
            for check in checks {
                output::line(&messages.check_line(&check.finding));
            }
        }
        OutputFormat::Json => match crate::print_json(&Report::new(checks)) {
            Ok(()) => {}
            Err(error) => return Failure::from(&error).report(format),
        },
    }
    ExitCode::from(exit_code(checks))
}

/// Whether the node has what Longhorn needs.
fn longhorn_check(host: &HostState) -> Finding {
    let needs = zeatend_plan::longhorn::needs(host);
    if needs.is_empty() {
        Finding::LonghornReady
    } else {
        Finding::LonghornMissing { needs }
    }
}

/// What `doctor` checks the network with, from the configuration.
struct Network {
    distribution: Distribution,
    /// The configured K3s or RKE2 release; `None` for the pinned one.
    version: Option<String>,
    mirrors: BTreeMap<String, Vec<String>>,
    hosts: BTreeMap<String, RegistryHost>,
    proxy: Option<Proxy>,
}

impl Network {
    /// Whether each registry mirror answers and, before an install, each release download.
    /// Any HTTP answer from a mirror passes: a mirror may ask for credentials at `/v2/`.
    async fn check(&self, downloads: bool) -> Vec<Finding> {
        let mut findings = Vec::new();
        if downloads {
            let agent = download::agent(self.proxy.as_ref(), &[]);
            let arch = facts::arch(std::env::consts::ARCH);
            for url in plan::release_urls(self.distribution, self.version.as_deref(), arch) {
                findings.push(match agent.status(&url).await {
                    Ok(status) if status < 400 => Finding::DownloadsOk { url },
                    Ok(status) => Finding::DownloadsNo {
                        url,
                        reason: format!("HTTP {status}"),
                    },
                    Err(error) => Finding::DownloadsNo {
                        url,
                        reason: reason(&error),
                    },
                });
            }
        }
        let direct = facts::addresses().await;
        for endpoint in self.mirrors.values().flatten() {
            let Some((url, host)) = registry::probe(endpoint) else {
                continue;
            };
            let ca = self.hosts.get(host).and_then(|h| h.ca_file.as_deref());
            let agent = match ca.map(fs::read) {
                None => download::agent(self.proxy.as_ref(), &direct),
                Some(Ok(pem)) => download::agent_trusting(self.proxy.as_ref(), &direct, &pem),
                Some(Err(error)) => {
                    findings.push(Finding::MirrorNo {
                        endpoint: endpoint.clone(),
                        reason: format!("{}: {error}", ca.unwrap_or_default()),
                    });
                    continue;
                }
            };
            findings.push(match agent.status(&url).await {
                Ok(_) => Finding::MirrorOk {
                    endpoint: endpoint.clone(),
                },
                Err(error) => Finding::MirrorNo {
                    endpoint: endpoint.clone(),
                    reason: reason(&error),
                },
            });
        }
        findings
    }
}

/// The cause of a failed download, without the URL the finding names already.
fn reason(error: &HostError) -> String {
    if let HostError::Download { reason, .. } = error {
        reason.clone()
    } else {
        error.to_string()
    }
}

/// The worst status of the checks.
fn worst(checks: &[Check]) -> Status {
    let rank = |status| match status {
        Status::Pass => 0,
        Status::Warn => 1,
        Status::Fail => 2,
    };
    checks
        .iter()
        .map(|c| c.status)
        .max_by_key(|&status| rank(status))
        .unwrap_or(Status::Pass)
}

/// The exit code of the worst check.
fn exit_code(checks: &[Check]) -> u8 {
    match worst(checks) {
        Status::Pass => 0,
        Status::Warn => 1,
        Status::Fail => 2,
    }
}

/// The checks of the cluster from this node. They stop at the first that leaves nothing more to
/// read: the service or the API server down.
async fn cluster(node: Node) -> Vec<Finding> {
    let layout = node.distribution.layout();
    let unit = layout.unit(node.role);
    let kubectl = match (node.distribution.rancher(), node.role) {
        (Some(_), Role::Server) => Kubectl::admin(node.distribution),
        (Some(rancher), Role::Worker) => join::own_kubectl(rancher),
        (None, _) => crate::kubesolo::kubectl(),
    };
    let mut found = Vec::new();
    if !systemd::is_enabled(unit).await {
        found.push(Finding::ServiceDisabled { unit });
    }
    if !systemd::is_active(unit).await {
        found.push(Finding::ServiceStopped { unit });
        return found;
    }
    found.push(Finding::ServiceRunning { unit });
    let admin = node.role == Role::Server;
    if admin {
        if kubectl.wait_ready(API_TIMEOUT).await.is_err() {
            found.push(Finding::ApiDown { unit });
            return found;
        }
        found.push(Finding::ApiReady);
    }
    found.push(record(node.distribution, layout.state_dir).await);
    match read_nodes(&kubectl, admin).await {
        Ok(nodes) if nodes.is_empty() => found.push(Finding::NodesNone { unit }),
        Ok(nodes) => {
            let kubectl = kubectl_command(node.distribution);
            found.push(readiness(&nodes, |name| {
                if admin {
                    format!("sudo {kubectl} describe node {name}")
                } else {
                    format!("sudo journalctl -u {unit} -n 100")
                }
            }));
            found.extend(reserves(&nodes, node.distribution));
            if admin {
                found.extend(etcd(&nodes));
            }
        }
        Err(error) => found.push(Finding::NodesUnknown {
            reason: error.to_string(),
        }),
    }
    if (node.distribution, node.role) == (Distribution::K3s, Role::Server) {
        found.push(match kubectl.raw_text("/metrics").await {
            Ok(metrics) => gomemlimit(&metrics),
            Err(error) => Finding::GomemlimitUnknown {
                reason: error.to_string(),
            },
        });
    }
    if let (Some(rancher), Role::Server) = (node.distribution.rancher(), node.role) {
        let path = format!("{}/server/cred/encryption-config.json", layout.data_dir);
        let config = fs::read_to_string(path).ok();
        found.push(secrets_encryption(rancher, config.as_deref()));
    }
    found
}

/// The install record that `apply` or `join` wrote in `state_dir`, else the one of the
/// zeabur-installer install that zeatend takes over.
async fn record(distribution: Distribution, state_dir: &str) -> Finding {
    let path = Path::new(state_dir).join(RECORD_FILE).display().to_string();
    match crate::installer::read_record(distribution).await {
        Ok(Some(Record {
            writer: Writer::Zeatend(version),
            ..
        })) if check_zeatend_version(&version).is_err() => Finding::RecordNewer {
            zeatend_version: version,
        },
        Ok(Some(record)) => Finding::RecordOk {
            writer: record.writer.to_string(),
        },
        Ok(None) | Err(_) => Finding::RecordMissing { path },
    }
}

/// Every node with an admin kubeconfig; else this node, read with the kubelet's credentials.
async fn read_nodes(kubectl: &Kubectl, admin: bool) -> Result<Vec<v1::Node>, InstallError> {
    if admin {
        let list: List<v1::Node> = kubectl.raw("/api/v1/nodes").await?;
        return Ok(list.items);
    }
    let name = facts::installed_node_name(Path::new("/")).ok_or(InstallError::NoKubeletNode)?;
    let node = kubectl.get("node", &name, None).await?;
    Ok(vec![node.ok_or(InstallError::NoSuchNode(name))?])
}

/// The command line of the admin `kubectl` of `distribution`.
fn kubectl_command(distribution: Distribution) -> String {
    let layout = distribution.layout();
    format!(
        "{} --kubeconfig {}",
        layout.kubectl, layout.admin_kubeconfig
    )
}

fn name(node: &v1::Node) -> String {
    node.metadata.name.clone().unwrap_or_default()
}

/// Whether the nodes are Ready. `command` gives the command that shows why a node is not.
fn readiness(nodes: &[v1::Node], command: impl Fn(&str) -> String) -> Finding {
    let (ready, not_ready): (Vec<&v1::Node>, Vec<&v1::Node>) =
        nodes.iter().partition(|n| join::ready_since(n, None));
    let names = |nodes: Vec<&v1::Node>| nodes.into_iter().map(name).collect::<Vec<_>>();
    if not_ready.is_empty() {
        return Finding::NodesReady {
            names: names(ready),
        };
    }
    let names = names(not_ready);
    Finding::NodesNotReady {
        command: command(names.first().map_or("", String::as_str)),
        names,
    }
}

/// Whether etcd keeps a majority when a member goes down, from the nodes that run one. A member
/// runs in the server process on K3s and in a static pod on RKE2, so a node that is not Ready
/// counts as a member down. Nothing to say with one member or none (`SQLite`).
fn etcd(nodes: &[v1::Node]) -> Option<Finding> {
    let members: Vec<&v1::Node> = nodes.iter().filter(|n| join::etcd_member(n)).collect();
    let down: Vec<String> = members
        .iter()
        .filter(|n| !join::ready_since(n, None))
        .map(|n| name(n))
        .collect();
    let names = || members.iter().map(|n| name(n)).collect::<Vec<_>>();
    match members.len() {
        0 | 1 => None,
        count if !down.is_empty() => Some(Finding::EtcdDown {
            down,
            members: count,
        }),
        2 => Some(Finding::EtcdTwo { members: names() }),
        _ => Some(Finding::EtcdReady { members: names() }),
    }
}

/// The memory each kubelet keeps from pods: capacity less allocatable. Too little leaves pods able
/// to take the memory the OS needs.
fn reserves(nodes: &[v1::Node], distribution: Distribution) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut low = Vec::new();
    for node in nodes {
        let memory = |field: Option<&BTreeMap<String, Quantity>>| {
            field?.get("memory").and_then(|q| bytes(&q.0))
        };
        let status = node.status.as_ref();
        match (
            memory(status.and_then(|s| s.capacity.as_ref())),
            memory(status.and_then(|s| s.allocatable.as_ref())),
        ) {
            (Some(capacity), Some(allocatable)) => {
                let kept_bytes = capacity.saturating_sub(allocatable);
                if kept_bytes < OS_IDLE_BYTES {
                    low.push(Kept {
                        name: name(node),
                        kept_bytes,
                    });
                }
            }
            _ => found.push(Finding::ReservesUnknown { name: name(node) }),
        }
    }
    if !low.is_empty() {
        found.push(Finding::ReservesLow {
            nodes: low,
            needed_bytes: OS_IDLE_BYTES,
            distribution,
        });
    } else if found.is_empty() && !nodes.is_empty() {
        found.push(Finding::ReservesSet {
            names: nodes.iter().map(name).collect(),
        });
    }
    found
}

/// Whether the `GOMEMLIMIT` of `k3s server` leaves its heap room, from the API server's metrics.
fn gomemlimit(metrics: &str) -> Finding {
    match GoMemory::parse(metrics) {
        Some(memory) if memory.binds() => Finding::GomemlimitBinding {
            memory,
            suggested: MemoryPreset::fitting(memory.needed_bytes()),
        },
        Some(memory) => Finding::GomemlimitOk { memory },
        None => Finding::GomemlimitUnknown {
            reason: "/metrics has no Go GC metrics".to_owned(),
        },
    }
}

/// A Kubernetes memory quantity, such as `3461052Ki` or `2Gi`, in bytes; `None` for a form a
/// node does not report, such as a fraction or an exponent.
fn bytes(quantity: &str) -> Option<u64> {
    let split = quantity
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(quantity.len());
    let (number, suffix) = quantity.split_at(split);
    let shift: u32 = match suffix {
        "" => 0,
        "Ki" => 10,
        "Mi" => 20,
        "Gi" => 30,
        "Ti" => 40,
        "k" => return number.parse::<u64>().ok()?.checked_mul(1000),
        "M" => return number.parse::<u64>().ok()?.checked_mul(1_000_000),
        "G" => return number.parse::<u64>().ok()?.checked_mul(1_000_000_000),
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(1 << shift)
}

/// Whether kube-apiserver writes Secrets encrypted, from the first `secrets` provider of the
/// encryption configuration.
fn secrets_encryption(distribution: Rancher, config: Option<&str>) -> Finding {
    let config: EncryptionConfiguration = config
        .and_then(|c| serde_json::from_str(c).ok())
        .unwrap_or_default();
    let writer = config
        .resources
        .iter()
        .find(|r| r.resources.iter().any(|n| n == "secrets"))
        .and_then(|r| r.providers.first()?.keys().next().cloned());
    match writer {
        Some(provider) if provider != "identity" => Finding::SecretsEncrypted { provider },
        _ => Finding::SecretsPlain { distribution },
    }
}

/// The fields zeatend reads of kube-apiserver's `EncryptionConfiguration`
/// (`apiserver.config.k8s.io/v1`).
#[derive(Debug, Default, Deserialize)]
struct EncryptionConfiguration {
    #[serde(default)]
    resources: Vec<ResourceConfiguration>,
}

/// Resources and the providers that write and read them, in order. Each provider has one key,
/// its name.
#[derive(Debug, Deserialize)]
struct ResourceConfiguration {
    #[serde(default)]
    resources: Vec<String>,
    #[serde(default)]
    #[expect(
        clippy::zero_sized_map_values,
        reason = "a provider is a map with one key, its name, which is all that is read"
    )]
    providers: Vec<BTreeMap<String, IgnoredAny>>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_running_service_disabled_at_boot_warns() {
        let unit = "k3s-agent";
        let checks = [
            Check::from(Finding::ServiceDisabled { unit }),
            Check::from(Finding::ServiceRunning { unit }),
        ];
        assert_eq!(exit_code(&checks), 1);
    }

    #[test]
    fn the_worst_check_sets_the_exit_code() {
        let checks = |findings: Vec<Finding>| -> Vec<Check> {
            findings.into_iter().map(Check::from).collect()
        };
        assert_eq!(exit_code(&[]), 0);
        assert_eq!(exit_code(&checks(vec![Finding::ApiReady])), 0);
        let warn = Finding::RecordMissing {
            path: String::new(),
        };
        assert_eq!(exit_code(&checks(vec![Finding::ApiReady, warn.clone()])), 1);
        let fail = Finding::ServiceStopped { unit: "k3s" };
        assert_eq!(exit_code(&checks(vec![fail, warn, Finding::ApiReady])), 2);
    }

    #[test]
    fn the_json_report_has_the_status_the_exit_code_and_each_check_with_its_text() {
        let checks = [
            Check::from(Finding::ApiReady),
            Check::from(Finding::ServiceStopped { unit: "k3s" }),
        ];
        let report = serde_json::to_value(Report::new(&checks)).unwrap();
        assert_eq!(report["status"], "fail");
        assert_eq!(report["exitCode"], 2);
        let first = &report["checks"][0];
        assert_eq!(first["name"], "api");
        assert_eq!(first["status"], "pass");
        assert!(first["message"].as_str().is_some_and(|m| !m.is_empty()));
        assert_eq!(report["checks"][1]["status"], "fail");
        assert_eq!(
            serde_json::to_value(Report::new(&[])).unwrap()["status"],
            "pass"
        );
    }

    fn node(name: &str, ready: &str, capacity: &str, allocatable: &str) -> v1::Node {
        typed(json!({"metadata": {"name": name}, "status": {
            "conditions": [{"type": "Ready", "status": ready}],
            "capacity": {"memory": capacity},
            "allocatable": {"memory": allocatable},
        }}))
    }

    fn typed(value: serde_json::Value) -> v1::Node {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn etcd_is_read_from_the_nodes_that_run_a_member() {
        let server = |name: &str, ready: &str| {
            typed(json!({
                "metadata": {"name": name, "labels": {"node-role.kubernetes.io/etcd": "true"}},
                "status": {"conditions": [{"type": "Ready", "status": ready}]},
            }))
        };
        let worker = node("w", "False", "", "");
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(etcd(&[server("a", "True"), worker.clone()]), None);
        assert_eq!(
            etcd(&[server("a", "True"), server("b", "True")]),
            Some(Finding::EtcdTwo {
                members: names(&["a", "b"])
            })
        );
        assert_eq!(
            etcd(&[
                server("a", "True"),
                server("b", "True"),
                server("c", "True"),
                worker
            ]),
            Some(Finding::EtcdReady {
                members: names(&["a", "b", "c"])
            })
        );
        assert_eq!(
            etcd(&[
                server("a", "True"),
                server("b", "Unknown"),
                server("c", "True")
            ]),
            Some(Finding::EtcdDown {
                down: names(&["b"]),
                members: 3
            })
        );
    }

    #[test]
    fn nodes_that_are_not_ready_are_named_with_the_command_for_the_first() {
        let nodes = [
            node("a", "True", "", ""),
            node("b", "Unknown", "", ""),
            typed(json!({"metadata": {"name": "c"}})),
        ];
        let describe = |name: &str| format!("sudo kubectl describe node {name}");
        assert_eq!(
            readiness(&nodes, describe),
            Finding::NodesNotReady {
                names: vec!["b".to_owned(), "c".to_owned()],
                command: "sudo kubectl describe node b".to_owned(),
            }
        );
        assert_eq!(
            readiness(&nodes[..1], describe),
            Finding::NodesReady {
                names: vec!["a".to_owned()],
            }
        );
    }

    #[test]
    fn a_kubelet_that_keeps_less_than_the_os_needs_is_named() {
        // What K3s on a 2 GiB host keeps with zeatend's reserves: 350 + 100 + 200 MiB.
        let k3s = node("k3s", "True", "2000000Ki", "1334400Ki");
        // KubeSolo without reserves: the kubelet's default hard threshold of 100 MiB, as read
        // from a KubeSolo node.
        let kubesolo = node("solo", "True", "3461052Ki", "3358652Ki");
        let bare = node("bare", "True", "4Gi", "4Gi");
        assert_eq!(
            reserves(&[k3s.clone(), kubesolo, bare], Distribution::KubeSolo),
            [Finding::ReservesLow {
                nodes: vec![
                    Kept {
                        name: "solo".to_owned(),
                        kept_bytes: 100 << 20
                    },
                    Kept {
                        name: "bare".to_owned(),
                        kept_bytes: 0
                    },
                ],
                needed_bytes: OS_IDLE_BYTES,
                distribution: Distribution::KubeSolo,
            }]
        );
        assert_eq!(
            reserves(std::slice::from_ref(&k3s), Distribution::K3s),
            [Finding::ReservesSet {
                names: vec!["k3s".to_owned()]
            }]
        );
        assert_eq!(
            reserves(
                &[typed(json!({"metadata": {"name": "x"}}))],
                Distribution::K3s
            ),
            [Finding::ReservesUnknown {
                name: "x".to_owned()
            }]
        );
        assert_eq!(reserves(&[], Distribution::K3s), []);
    }

    #[test]
    fn the_node_list_of_the_api_reads_as_nodes() {
        let node: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/node.json")).unwrap();
        let list: List<v1::Node> = serde_json::from_value(json!({
            "apiVersion": "v1",
            "kind": "NodeList",
            "metadata": {"resourceVersion": "812"},
            "items": [node],
        }))
        .unwrap();
        let describe = |name: &str| format!("sudo kubectl describe node {name}");
        assert_eq!(
            readiness(&list.items, describe),
            Finding::NodesReady {
                names: vec!["k3s-1".to_owned()]
            }
        );
        assert_eq!(
            reserves(&list.items, Distribution::K3s),
            [Finding::ReservesSet {
                names: vec!["k3s-1".to_owned()]
            }]
        );
    }

    #[test]
    fn a_binding_gomemlimit_names_the_preset_that_fits() {
        // The metrics of the K3s server in zeatend#171: 856 watches, a live heap of 753 MB.
        let issue = "go_gc_heap_live_bytes 7.53e+08\ngo_gc_heap_goal_bytes 1.02e+09\n\
                     go_gc_gomemlimit_bytes 1.60e+09\ngo_gc_limiter_last_enabled_gc_cycle 18631\n\
                     go_memory_classes_total_bytes 1.9e+09\n\
                     go_memory_classes_heap_objects_bytes 1.0e+09\n\
                     go_memory_classes_heap_unused_bytes 1.0e+08\n\
                     go_memory_classes_heap_free_bytes 5.0e+07\n\
                     go_memory_classes_heap_released_bytes 5.0e+08\n";
        let Finding::GomemlimitBinding { suggested, .. } = gomemlimit(issue) else {
            panic!("{:?}", gomemlimit(issue));
        };
        assert_eq!(suggested, MemoryPreset::Large);
        let roomy = issue
            .replace("1.02e+09", "1.6e+09")
            .replace("cycle 18631", "cycle 0");
        assert!(matches!(gomemlimit(&roomy), Finding::GomemlimitOk { .. }));
        assert!(matches!(
            gomemlimit("go_goroutines 10\n"),
            Finding::GomemlimitUnknown { .. }
        ));
    }

    #[test]
    fn memory_quantities_read_as_bytes() {
        assert_eq!(bytes("3461052Ki"), Some(3_461_052 * 1024));
        assert_eq!(bytes("2Gi"), Some(2 << 30));
        assert_eq!(bytes("1000"), Some(1000));
        assert_eq!(bytes("2G"), Some(2_000_000_000));
        assert_eq!(bytes("1.5Gi"), None);
        assert_eq!(bytes(""), None);
    }

    #[test]
    fn secrets_are_encrypted_only_when_the_first_provider_is_not_identity() {
        let config = |first: &str| {
            json!({
                "kind": "EncryptionConfiguration",
                "apiVersion": "apiserver.config.k8s.io/v1",
                "resources": [{
                    "resources": ["secrets"],
                    "providers": [
                        {(first): {"keys": [{"name": "aescbckey", "secret": "x"}]}},
                        {"identity": {}},
                    ],
                }],
            })
            .to_string()
        };
        let rke2 = config("aescbc");
        assert_eq!(
            secrets_encryption(Rancher::Rke2, Some(&rke2)),
            Finding::SecretsEncrypted {
                provider: "aescbc".to_owned()
            }
        );
        let plain = Finding::SecretsPlain {
            distribution: Rancher::K3s,
        };
        let identity = config("identity");
        assert_eq!(secrets_encryption(Rancher::K3s, Some(&identity)), plain);
        assert_eq!(secrets_encryption(Rancher::K3s, Some("{}")), plain);
        assert_eq!(secrets_encryption(Rancher::K3s, None), plain);
    }
}
