//! An explicit worker test. Ordinary doctor runs never create cluster resources.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;

use k8s_openapi::List;
use k8s_openapi::api::core::v1::{Node, Pod};
use serde::{Deserialize, Serialize};
use zeatend_host::kubectl::Kubectl;
use zeatend_host::{HostError, files};
use zeatend_plan::cluster::Distribution;
use zeatend_plan::finding::{Check, Finding};

use crate::join::ready_since;

const BASELINE: &str = "worker-capacity.json";

#[derive(Serialize, Deserialize)]
struct Capacity {
    uids: BTreeSet<String>,
    cpu: i64,
    memory: i64,
}

fn millicores(value: &str) -> Option<i64> {
    if let Some(millis) = value.strip_suffix('m') {
        millis.parse().ok()
    } else {
        value.parse::<i64>().ok()?.checked_mul(1000)
    }
}

fn capacity(nodes: &[Node]) -> Option<Capacity> {
    let mut total = Capacity {
        uids: BTreeSet::new(),
        cpu: 0,
        memory: 0,
    };
    for node in nodes {
        let resources = node.status.as_ref()?.allocatable.as_ref()?;
        let cpu = millicores(&resources.get("cpu")?.0)?;
        let memory = i64::try_from(super::bytes(&resources.get("memory")?.0)?).ok()?;
        if cpu < 0 || !total.uids.insert(node.metadata.uid.clone()?) {
            return None;
        }
        total.cpu = total.cpu.checked_add(cpu)?;
        total.memory = total.memory.checked_add(memory)?;
    }
    Some(total)
}

/// Keep only the latest inventory, with no token or other join credentials.
pub(crate) fn remember(dir: &str, nodes: &[Node]) -> Result<(), HostError> {
    let data = serde_json::to_vec(&capacity(nodes)).map_err(|e| HostError::Parse {
        what: BASELINE.to_owned(),
        reason: e.to_string(),
    })?;
    files::write(&Path::new(dir).join(BASELINE), 0o600, &data).map(drop)
}

fn change(mut before: Capacity, nodes: &[Node], worker: &Node) -> Option<Finding> {
    let after = capacity(nodes)?;
    if !before.uids.insert(worker.metadata.uid.clone()?) || before.uids != after.uids {
        return None;
    }
    Some(Finding::WorkerCapacity {
        cpu_millis: after.cpu.checked_sub(before.cpu)?,
        memory_bytes: after.memory.checked_sub(before.memory)?,
    })
}

fn blocked(node: &Node) -> Option<&'static str> {
    if !ready_since(node, None) {
        return Some("not Ready");
    }
    let spec = node.spec.as_ref()?;
    if spec.unschedulable == Some(true) {
        return Some("cordoned");
    }
    for taint in spec.taints.iter().flatten() {
        match taint.effect.as_str() {
            "NoSchedule" => return Some("NoSchedule taint"),
            "NoExecute" => return Some("NoExecute taint"),
            _ => {}
        }
    }
    None
}

pub(super) async fn verify(distribution: Distribution, target: &str) -> Vec<Check> {
    let mut checks = Vec::new();
    let k = Kubectl::admin(distribution);
    let result = check(&k, distribution.layout().state_dir, target, &mut checks).await;
    checks.push(
        match result {
            Ok(peer) => Finding::WorkerVerified {
                worker: target.to_owned(),
                peer,
            },
            Err(reason) => Finding::WorkerFailed {
                worker: target.to_owned(),
                reason,
            },
        }
        .into(),
    );
    checks
}

async fn check(
    k: &Kubectl,
    dir: &str,
    target: &str,
    checks: &mut Vec<Check>,
) -> Result<String, String> {
    if target.is_empty()
        || !target
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-'))
    {
        return Err("expected a node name".to_owned());
    }
    k.wait(&[
        &format!("node/{target}"),
        "--for=condition=Ready",
        "--timeout=5m",
    ])
    .await
    .map_err(|e| e.to_string())?;
    let nodes: List<Node> = k.raw("/api/v1/nodes").await.map_err(|e| e.to_string())?;
    let worker = nodes
        .items
        .iter()
        .find(|n| n.metadata.name.as_deref() == Some(target))
        .ok_or("node disappeared after becoming Ready")?;
    let delta = std::fs::read(Path::new(dir).join(BASELINE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .and_then(|before| change(before, &nodes.items, worker));
    checks.push(delta.unwrap_or(Finding::WorkerCapacityUnknown).into());
    if let Some(reason) = blocked(worker) {
        return Err(format!("{reason}. Check kubectl describe node {target}"));
    }
    let peer = nodes
        .items
        .iter()
        .filter(|n| blocked(n).is_none())
        .filter_map(|n| n.metadata.name.as_deref())
        .find(|&name| name != target)
        .ok_or("no other Ready, schedulable node for the network test")?;
    probe(k, target, peer).await?;
    Ok(peer.to_owned())
}

const NAMESPACE: &[u8] =
    b"apiVersion: v1\nkind: Namespace\nmetadata:\n  generateName: zeatend-check-\n";

async fn probe(k: &Kubectl, target: &str, peer: &str) -> Result<(), String> {
    let ns = k
        .run(
            &[
                "create",
                "-f",
                "-",
                "-o",
                "jsonpath={.metadata.name}",
                "--request-timeout=20s",
            ],
            Some(NAMESPACE),
        )
        .await
        .map_err(|e| e.to_string())?;
    if !ns.starts_with("zeatend-check-") {
        return Err("could not identify the temporary namespace".to_owned());
    }
    let result = tokio::select! {
        result = traffic(k, &ns, target, peer) => result,
        _ = tokio::signal::ctrl_c() => Err("interrupted".to_owned()),
    };
    if let Err(error) = k
        .run(
            &[
                "delete",
                "namespace",
                &ns,
                "--timeout=2m",
                "--ignore-not-found",
                "--request-timeout=130s",
            ],
            None,
        )
        .await
    {
        return Err(format!(
            "{}cleanup failed: {error}. Check kubectl get namespace {ns}",
            result.err().map_or_else(String::new, |e| format!("{e}. "))
        ));
    }
    result.map_err(|e| format!("{e}. Test namespace deleted."))
}

fn manifest(name: &str, node: &str) -> String {
    include_str!("probe.yaml")
        .replace("PROBE_NAME", name)
        .replace("NODE_NAME", node)
}

async fn traffic(k: &Kubectl, ns: &str, target: &str, peer: &str) -> Result<(), String> {
    for (name, node) in [("worker", target), ("peer", peer)] {
        k.run(
            &["create", "-n", ns, "-f", "-", "--request-timeout=20s"],
            Some(manifest(name, node).as_bytes()),
        )
        .await
        .map_err(|e| e.to_string())?;
    }
    k.wait(&[
        "-n",
        ns,
        "pod/worker",
        "pod/peer",
        "--for=condition=Ready",
        "--timeout=2m",
    ])
    .await
    .map_err(|e| format!("{e}. Check scheduling and busybox pulls on {target} and {peer}"))?;
    let worker_ip = address(k, ns, "worker", target).await?;
    let peer_ip = address(k, ns, "peer", peer).await?;
    reach(k, ns, "worker", "peer", peer_ip).await?;
    reach(k, ns, "peer", "worker", worker_ip).await
}

async fn address(k: &Kubectl, ns: &str, name: &str, node: &str) -> Result<IpAddr, String> {
    let pod: Pod = k
        .get("pod", name, Some(ns))
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing Pod {name}"))?;
    if pod.spec.and_then(|s| s.node_name).as_deref() != Some(node) {
        return Err(format!("Pod {name} did not land on {node}"));
    }
    pod.status
        .and_then(|s| s.pod_ip)
        .ok_or_else(|| format!("missing IP for Pod {name}"))?
        .parse()
        .map_err(|e| format!("invalid IP for Pod {name}: {e}"))
}

async fn reach(k: &Kubectl, ns: &str, from: &str, to: &str, ip: IpAddr) -> Result<(), String> {
    let url = format!("http://{}/", std::net::SocketAddr::new(ip, 8080));
    let reply = k
        .run(
            &[
                "exec",
                "-n",
                ns,
                from,
                "--request-timeout=15s",
                "--",
                "wget",
                "-T",
                "5",
                "-qO-",
                &url,
            ],
            None,
        )
        .await
        .map_err(|e| {
            format!("{from} to {to}: {e}. Check network policies and the node firewall")
        })?;
    if reply.trim() != to {
        return Err(format!("{from} received an unexpected response from {to}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn node(uid: &str, cpu: &str, memory: &str) -> Node {
        serde_json::from_value(json!({
            "metadata":{"uid":uid,"name":uid},
            "spec":{},
            "status":{"allocatable":{"cpu":cpu,"memory":memory},
                "conditions":[{"type":"Ready","status":"True"}]}
        }))
        .unwrap()
    }

    #[test]
    fn compare_only_the_expected_join_and_include_changes_on_existing_nodes() {
        let before = || capacity(&[node("server", "2", "2Gi")]).unwrap();
        let nodes = [node("server", "1500m", "1Gi"), node("worker", "1", "512Mi")];
        assert_eq!(
            change(before(), &nodes, &nodes[1]),
            Some(Finding::WorkerCapacity {
                cpu_millis: 500,
                memory_bytes: -536_870_912
            })
        );
        assert_eq!(change(before(), &nodes, &nodes[0]), None);
        assert_eq!(change(before(), &nodes[1..], &nodes[1]), None);
        assert!(capacity(&[node("worker", "unknown", "512Mi")]).is_none());
    }

    #[test]
    fn skip_nodes_that_cannot_accept_the_probe() {
        let mut n = node("worker", "1", "1Gi");
        assert_eq!(blocked(&n), None);
        n.spec.as_mut().unwrap().unschedulable = Some(true);
        assert_eq!(blocked(&n), Some("cordoned"));
        for (effect, expected) in [
            ("PreferNoSchedule", None),
            ("NoSchedule", Some("NoSchedule taint")),
            ("NoExecute", Some("NoExecute taint")),
        ] {
            n.spec = Some(
                serde_json::from_value(json!({"taints":[{"key":"test","effect":effect}]})).unwrap(),
            );
            assert_eq!(blocked(&n), expected);
        }
        n.status = None;
        assert_eq!(blocked(&n), Some("not Ready"));
    }

    #[test]
    fn the_scheduler_places_an_unprivileged_probe_on_the_requested_node() {
        let pod: Pod = serde_saphyr::from_str(&manifest("worker", "worker-2")).unwrap();
        let spec = pod.spec.unwrap();
        assert!(spec.node_name.is_none());
        assert_eq!(spec.automount_service_account_token, Some(false));
        let selector = spec
            .affinity
            .unwrap()
            .node_affinity
            .unwrap()
            .required_during_scheduling_ignored_during_execution
            .unwrap();
        let fields = selector.node_selector_terms[0]
            .match_fields
            .as_ref()
            .unwrap();
        assert_eq!(fields[0].key, "metadata.name");
        assert_eq!(fields[0].values.as_ref().unwrap(), &["worker-2"]);
        let context = spec.security_context.unwrap();
        assert_eq!(context.run_as_non_root, Some(true));
        assert_eq!(context.seccomp_profile.unwrap().type_, "RuntimeDefault");
        let container = spec.containers[0].security_context.as_ref().unwrap();
        assert_eq!(container.allow_privilege_escalation, Some(false));
        assert_eq!(
            container
                .capabilities
                .as_ref()
                .unwrap()
                .drop
                .as_ref()
                .unwrap(),
            &["ALL"]
        );
    }
}
