//! The Kubernetes distributions: `KubeSolo`, K3s and RKE2, and the host files K3s and RKE2 share.
//!
//! RKE2's server is K3s's, so both read the same keys from `/etc/rancher/<name>/config.yaml`, then
//! `config.yaml.d/*.yaml` in name order. K3s is one process with `SQLite`, or with embedded etcd
//! when the first server sets `cluster-init`; then more servers can join. RKE2 runs the control
//! plane as static pods with etcd. With etcd, three servers keep the control plane up when one
//! fails. K3s runs its packaged flannel VXLAN and the kube-router policy controller;
//! RKE2 brings Canal, Calico's policy engine on flannel. `KubeSolo` is one node with no workers,
//! for hosts with little memory.

use std::collections::BTreeMap;

use k8s_openapi::api::networking::v1::{
    NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicySpec,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{
    LabelSelector, LabelSelectorRequirement, ObjectMeta,
};
use serde::{Deserialize, Serialize};

use crate::authentication::ApiServer;
use crate::config::{Component, Role};
use crate::pins::{K3S, KUBESOLO, RKE2};
use crate::size::to_mib;
use crate::tuning::{HostTuning, MemoryPreset};
use crate::uninstall::{Remove, parent};
use crate::{PlanError, ports};

/// The Kubernetes distribution zeatend installs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Distribution {
    /// `KubeSolo`: one node and no workers, for a host with little memory.
    #[serde(rename = "kubesolo")]
    KubeSolo,
    /// K3s, hardened like RKE2's `cis` profile, with flannel VXLAN and kube-router. Workers, and
    /// more servers when the first one runs etcd.
    #[default]
    K3s,
    /// RKE2 with its `cis` profile and Canal. Servers and workers.
    Rke2,
}

impl Distribution {
    /// Its name in configuration files.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::KubeSolo => "kubesolo",
            Self::K3s => "k3s",
            Self::Rke2 => "rke2",
        }
    }

    /// Its name for people.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::KubeSolo => "KubeSolo",
            Self::K3s => "K3s",
            Self::Rke2 => "RKE2",
        }
    }

    /// Where it keeps its files.
    #[must_use]
    pub const fn layout(self) -> &'static Layout {
        match self {
            Self::KubeSolo => &KUBESOLO_LAYOUT,
            Self::K3s => &K3S_LAYOUT,
            Self::Rke2 => &RKE2_LAYOUT,
        }
    }

    /// How the distribution packages `component`; `None` when it does not package it.
    #[must_use]
    pub const fn packaged(self, component: Component) -> Option<Packaged> {
        let (manifest, setting, item) = match (self, component) {
            (Self::K3s, Component::Traefik) => ("traefik", Setting::Disable, "traefik"),
            (Self::K3s, Component::MetricsServer) => {
                ("metrics-server", Setting::Disable, "metrics-server")
            }
            (Self::K3s, Component::LocalStorage) => {
                ("local-storage", Setting::Disable, "local-storage")
            }
            // RKE2 chooses its ingress controller, and `traefik` is not an item of `disable`.
            (Self::Rke2, Component::Traefik) => {
                ("rke2-traefik", Setting::IngressController, "none")
            }
            (Self::Rke2, Component::MetricsServer) => (
                "rke2-metrics-server",
                Setting::Disable,
                "rke2-metrics-server",
            ),
            (Self::Rke2, Component::LocalStorage) | (Self::KubeSolo, _) => return None,
        };
        Some(Packaged {
            manifest,
            setting,
            item,
        })
    }

    /// K3s or RKE2, which take workers and share a server; `None` for `KubeSolo`.
    #[must_use]
    pub const fn rancher(self) -> Option<Rancher> {
        match self {
            Self::KubeSolo => None,
            Self::K3s => Some(Rancher::K3s),
            Self::Rke2 => Some(Rancher::Rke2),
        }
    }

    /// The pinned release.
    #[must_use]
    pub const fn pinned_version(self) -> &'static str {
        match self {
            Self::KubeSolo => KUBESOLO.version,
            Self::K3s => K3S.version,
            Self::Rke2 => RKE2.version,
        }
    }

    /// The Kubernetes minor of the pinned release.
    #[must_use]
    pub const fn kubernetes(self) -> &'static str {
        match self {
            Self::KubeSolo => KUBESOLO.kubernetes,
            Self::K3s => K3S.kubernetes,
            Self::Rke2 => RKE2.kubernetes,
        }
    }
}

impl From<Rancher> for Distribution {
    fn from(rancher: Rancher) -> Self {
        match rancher {
            Rancher::K3s => Self::K3s,
            Rancher::Rke2 => Self::Rke2,
        }
    }
}

/// What a node or the server uses a port for. Serialized as a camelCase key; an interface words
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PortUse {
    /// The Kubernetes API server.
    KubernetesApi,
    /// The K3s server, where the Kubernetes API and the K3s supervisor share one port.
    K3sApiAndSupervisor,
    /// The RKE2 supervisor, which nodes join through.
    Rke2Supervisor,
    /// The kubelet.
    Kubelet,
    /// etcd's clients.
    EtcdClient,
    /// etcd's peers.
    EtcdPeer,
    /// HTTP ingress: `ServiceLB` holds it on every node for a `LoadBalancer` Service.
    ServiceLbHttp,
    /// HTTPS ingress: `ServiceLB` holds it on every node for a `LoadBalancer` Service.
    ServiceLbHttps,
    /// HTTP ingress: `KubeSolo` gives a `LoadBalancer` Service this host's address.
    KubeSoloHttp,
    /// HTTPS ingress: `KubeSolo` gives a `LoadBalancer` Service this host's address.
    KubeSoloHttps,
    /// `KubeSolo`'s node-assignment webhook.
    KubeSoloWebhook,
    /// flannel's VXLAN, between pods on different K3s nodes.
    FlannelVxlan,
    /// Canal's VXLAN, between pods on different RKE2 nodes.
    CanalVxlan,
}

/// An IP address family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpFamily {
    /// IPv4.
    V4,
    /// IPv6.
    V6,
}

/// K3s or RKE2: the distributions that run the same server, take workers and read
/// `/etc/rancher/<name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rancher {
    /// K3s.
    K3s,
    /// RKE2.
    Rke2,
}

/// Where a distribution keeps its files and what it runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The systemd unit of a server, or of `KubeSolo`.
    pub server_unit: &'static str,
    /// The systemd unit of a worker; `None` when the distribution takes no workers.
    pub agent_unit: Option<&'static str>,
    /// The distribution's binary.
    pub binary: &'static str,
    /// Its configuration directory.
    pub config_dir: &'static str,
    /// The cluster's data, certificates and images on this host.
    pub data_dir: &'static str,
    /// zeatend's downloads and install record.
    pub state_dir: &'static str,
    /// The `kubectl` that matches the server.
    pub kubectl: &'static str,
    /// The cluster-admin kubeconfig, kept for emergencies.
    pub admin_kubeconfig: &'static str,
    /// The kubelet's client certificate, whose subject names the node.
    pub kubelet_cert: &'static str,
    /// The kubeconfig zeatend writes for the person's own computer; `None` when the admin
    /// kubeconfig serves.
    pub kubeconfig: Option<&'static str>,
    /// The distribution's uninstall of a server; `None` when zeatend removes it itself.
    pub server_uninstall: Option<&'static str>,
    /// The distribution's uninstall of a worker.
    pub agent_uninstall: Option<&'static str>,
    /// Stops the distribution, its containers and their mounts.
    pub killall: Option<&'static str>,
    /// The volumes of the distribution's local-path provisioner.
    pub local_path: Option<&'static str>,
}

impl Layout {
    /// The systemd unit of a node with `role`. `KubeSolo` has servers only.
    #[must_use]
    pub const fn unit(&self, role: Role) -> &'static str {
        match (role, self.agent_unit) {
            (Role::Worker, Some(unit)) => unit,
            _ => self.server_unit,
        }
    }

    /// The distribution's uninstall of a node with `role`.
    #[must_use]
    pub const fn uninstall(&self, role: Role) -> Option<&'static str> {
        match role {
            Role::Server => self.server_uninstall,
            Role::Worker => self.agent_uninstall,
        }
    }
}

const K3S_LAYOUT: Layout = Layout {
    server_unit: "k3s",
    agent_unit: Some("k3s-agent"),
    binary: crate::k3s::BINARY,
    config_dir: "/etc/rancher/k3s",
    data_dir: "/var/lib/rancher/k3s",
    state_dir: RANCHER_STATE_DIR,
    kubectl: "/var/lib/rancher/k3s/data/current/bin/kubectl",
    admin_kubeconfig: "/etc/rancher/k3s/k3s.yaml",
    kubelet_cert: "/var/lib/rancher/k3s/agent/client-kubelet.crt",
    kubeconfig: None,
    server_uninstall: Some("/usr/local/bin/k3s-uninstall.sh"),
    agent_uninstall: Some("/usr/local/bin/k3s-agent-uninstall.sh"),
    killall: Some("/usr/local/bin/k3s-killall.sh"),
    local_path: Some("/var/lib/rancher/k3s/storage"),
};

const RKE2_LAYOUT: Layout = Layout {
    server_unit: "rke2-server",
    agent_unit: Some("rke2-agent"),
    binary: "/usr/local/bin/rke2",
    config_dir: "/etc/rancher/rke2",
    data_dir: "/var/lib/rancher/rke2",
    state_dir: RANCHER_STATE_DIR,
    kubectl: "/var/lib/rancher/rke2/bin/kubectl",
    admin_kubeconfig: "/etc/rancher/rke2/rke2.yaml",
    kubelet_cert: "/var/lib/rancher/rke2/agent/client-kubelet.crt",
    kubeconfig: None,
    // From RKE2's tarball, unpacked into `rke2::PREFIX`.
    server_uninstall: Some("/usr/local/bin/rke2-uninstall.sh"),
    agent_uninstall: Some("/usr/local/bin/rke2-uninstall.sh"),
    killall: Some("/usr/local/bin/rke2-killall.sh"),
    local_path: None,
};

const KUBESOLO_LAYOUT: Layout = Layout {
    server_unit: "kubesolo",
    agent_unit: None,
    binary: "/usr/local/bin/kubesolo",
    config_dir: "/etc/kubesolo",
    data_dir: "/var/lib/kubesolo",
    state_dir: "/var/lib/zeatend",
    kubectl: "/var/lib/zeatend/bin/kubectl",
    admin_kubeconfig: "/var/lib/kubesolo/pki/admin/admin.kubeconfig",
    kubelet_cert: "/var/lib/kubesolo/pki/kubelet/kubelet.crt",
    kubeconfig: Some(crate::kubesolo::KUBECONFIG),
    server_uninstall: None,
    agent_uninstall: None,
    killall: None,
    local_path: Some("/var/lib/kubesolo/local-path-storage"),
};

/// zeatend's downloads and install record on K3s and RKE2.
const RANCHER_STATE_DIR: &str = "/var/lib/rancher/zeatend";

/// The files only K3s and RKE2 have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RancherPaths {
    /// Archives the distribution imports into containerd on every start.
    pub images_dir: &'static str,
    /// The join token of a joining node, mode 0600.
    pub join_token_file: &'static str,
    /// A server's own token; it joins servers and workers.
    pub server_token_file: &'static str,
    /// The kubelet's credentials on any node; a node may read its own Node object with them.
    pub kubelet_kubeconfig: &'static str,
    /// The server's certificates and keys. The distribution writes the certificates 0644; the
    /// CIS benchmark wants 0600.
    pub tls_dir: &'static str,
    /// The kernel parameters `protect-kernel-defaults` requires.
    pub sysctl_file: &'static str,
    /// zeatend's drop-in among the kubelet's configuration files.
    pub kubelet_drop_in: &'static str,
}

const K3S_PATHS: RancherPaths = RancherPaths {
    images_dir: "/var/lib/rancher/k3s/agent/images",
    join_token_file: "/etc/rancher/k3s/zeatend-join-token",
    server_token_file: "/var/lib/rancher/k3s/server/token",
    kubelet_kubeconfig: "/var/lib/rancher/k3s/agent/kubelet.kubeconfig",
    tls_dir: "/var/lib/rancher/k3s/server/tls",
    sysctl_file: "/etc/sysctl.d/60-k3s-cis.conf",
    kubelet_drop_in: "/var/lib/rancher/k3s/agent/etc/kubelet.conf.d/50-zeatend.conf",
};

const RKE2_PATHS: RancherPaths = RancherPaths {
    images_dir: "/var/lib/rancher/rke2/agent/images",
    join_token_file: "/etc/rancher/rke2/zeatend-join-token",
    server_token_file: "/var/lib/rancher/rke2/server/token",
    kubelet_kubeconfig: "/var/lib/rancher/rke2/agent/kubelet.kubeconfig",
    tls_dir: "/var/lib/rancher/rke2/server/tls",
    sysctl_file: "/etc/sysctl.d/60-rke2-cis.conf",
    kubelet_drop_in: "/var/lib/rancher/rke2/agent/etc/kubelet.conf.d/50-zeatend.conf",
};

/// containerd's `AppArmor` profile for containers, under the name containerd gives it.
pub const APPARMOR_PROFILE: &str = "/etc/apparmor.d/cri-containerd.apparmor.d";

/// containerd's default profile, which also lets a container's processes signal and trace each
/// other under the stacked label `cri-containerd.apparmor.d//&unconfined`.
///
/// Ubuntu's kernels from 7.0.0-41 on give containers that label when
/// `kernel.apparmor_restrict_unprivileged_unconfined` is 1, as on Ubuntu 26.04. containerd loads
/// its own profile only when none of that name is loaded, and `apparmor.service` loads this one at
/// boot.
#[must_use]
pub fn apparmor_profile() -> HostFile {
    HostFile {
        path: APPARMOR_PROFILE.to_owned(),
        mode: 0o644,
        content: include_str!("cri-containerd.apparmor.d").to_owned(),
    }
}

/// The inotify limits of every node, for every distribution.
pub const INOTIFY_SYSCTL_FILE: &str = "/etc/sysctl.d/60-zeatend-inotify.conf";

/// The inotify instances of root.
///
/// The containers of a node run as root on the host, so they share the one limit of root. The
/// kernel sets 128 (`inotify_user_setup` in `fs/notify/inotify/inotify_user.c`), and after a reboot
/// the pods that start last get none.
pub const INOTIFY_MAX_USER_INSTANCES: u64 = 1024;

/// The least `fs.inotify.max_user_watches` a node gets.
///
/// The value kind gives for clusters of many nodes on one host
/// (<https://kind.sigs.k8s.io/docs/user/known-issues/#pod-errors-due-to-too-many-open-files>).
/// The kernel's default is 1% of memory divided by the cost of a watch, from 8192 to 1048576, so a
/// host with less memory gets less. The value is a limit: the kernel uses memory only for the
/// watches that are made.
pub const INOTIFY_MIN_USER_WATCHES: u64 = 524_288;

/// The inotify limits, given the host's `fs.inotify.max_user_watches`.
///
/// A host with more watches keeps its value. A host with exactly the minimum keeps the line too:
/// that is what the next plan reads after this file is loaded.
#[must_use]
pub fn inotify_sysctl(host_watches: u64) -> HostFile {
    let watches = if host_watches <= INOTIFY_MIN_USER_WATCHES {
        format!("fs.inotify.max_user_watches={INOTIFY_MIN_USER_WATCHES}\n")
    } else {
        String::new()
    };
    HostFile {
        path: INOTIFY_SYSCTL_FILE.to_owned(),
        mode: 0o644,
        content: format!(
            "# Written by zeatend: containers share the inotify limits of root on the host.\n\
             fs.inotify.max_user_instances={INOTIFY_MAX_USER_INSTANCES}\n{watches}"
        ),
    }
}

/// RKE2 and its control plane at idle, containerd, kubelet and the network included. On a 4 GiB VM
/// with the default components, `free` showed 2640 MiB used, about 500 of it the components. The
/// rest is split by the process figures from that VM: kube-apiserver about 980, etcd 97,
/// kube-controller-manager 92, canal 59, then kubelet, containerd and the rest of RKE2.
const RKE2_IDLE_MIB: u64 = 1730;
// What the RKE2 control plane's processes used at idle on a 4 GiB VM (`RKE2_IDLE_MIB`).
const RKE2_APISERVER_IDLE_MIB: u64 = 980;
const RKE2_ETCD_IDLE_MIB: u64 = 97;
const RKE2_CONTROLLER_MANAGER_IDLE_MIB: u64 = 92;
const RKE2_CANAL_IDLE_MIB: u64 = 59;

// RKE2 asks for 512Mi for etcd and 256Mi for kube-controller-manager, which idle near 100Mi;
// less leaves more of what the reserves allow to pods.
const RKE2_ETCD_REQUEST_MIB: u64 = 256;
const RKE2_CONTROLLER_MANAGER_REQUEST_MIB: u64 = 128;
/// The memory requests of RKE2's static pods: kube-apiserver 1024, etcd, kube-controller-manager,
/// then kube-scheduler, kube-proxy and cloud-controller-manager at 128 each.
const RKE2_STATIC_PODS_REQUEST_MIB: u64 =
    1024 + RKE2_ETCD_REQUEST_MIB + RKE2_CONTROLLER_MANAGER_REQUEST_MIB + 3 * 128;
/// rke2-coredns and its autoscaler.
const RKE2_COREDNS_REQUEST_MIB: u64 = 144;
/// The least memory K3s needs: a 2 GiB host, less what the kernel and firmware keep, with the
/// reserves of [`MemoryPreset::Small`]. Below it, only `KubeSolo` fits.
const K3S_MIN_MEMORY_MIB: u64 = 1900;

impl Rancher {
    /// Both, in the order an interface lists them.
    pub const ALL: [Self; 2] = [Self::K3s, Self::Rke2];

    /// The same distribution.
    #[must_use]
    pub const fn distribution(self) -> Distribution {
        match self {
            Self::K3s => Distribution::K3s,
            Self::Rke2 => Distribution::Rke2,
        }
    }

    /// The files only K3s and RKE2 have.
    #[must_use]
    pub const fn paths(self) -> &'static RancherPaths {
        match self {
            Self::K3s => &K3S_PATHS,
            Self::Rke2 => &RKE2_PATHS,
        }
    }

    /// The directory whose manifests the server's deploy controller applies.
    #[must_use]
    pub const fn manifests_dir(self) -> &'static str {
        match self {
            Self::K3s => crate::k3s::MANIFESTS_DIR,
            Self::Rke2 => crate::rke2::MANIFESTS_DIR,
        }
    }

    /// The server port a node joins through: RKE2's supervisor, or K3s's, which shares the
    /// Kubernetes API's port.
    #[must_use]
    pub const fn join_port(self) -> u16 {
        match self {
            Self::K3s => ports::API_SERVER,
            Self::Rke2 => ports::SUPERVISOR,
        }
    }

    /// The memory the kubelet keeps from pods on an RKE2 server for RKE2 (`kube-reserved`).
    /// RKE2 runs the control plane in static pods, whose requests already count against what pods
    /// may use: this is what is left of RKE2 at idle without kube-apiserver, etcd,
    /// kube-controller-manager and canal.
    pub(crate) const RKE2_KUBE_RESERVED_MIB: u64 = RKE2_IDLE_MIB
        - (RKE2_APISERVER_IDLE_MIB
            + RKE2_ETCD_IDLE_MIB
            + RKE2_CONTROLLER_MANAGER_IDLE_MIB
            + RKE2_CANAL_IDLE_MIB);

    /// The kubelet's arguments. With the reserves, the pods' cgroup ends short of the OS and the
    /// distribution, so memory running out kills or evicts a pod, and not `k3s-server`. A worker
    /// has no control plane and reserves only the OS. Empty when `tuning` has no reserves.
    pub(crate) fn kubelet_args(tuning: &HostTuning, server: bool) -> Vec<String> {
        let Some(reserves) = tuning.kubelet else {
            return Vec::new();
        };
        let mut args: Vec<String> = KUBELET_ARGS.iter().map(|&a| a.to_owned()).collect();
        args.push(format!(
            "system-reserved=memory={}Mi",
            to_mib(reserves.system_bytes)
        ));
        if server {
            args.push(format!(
                "kube-reserved=memory={}Mi",
                to_mib(reserves.kube_bytes)
            ));
        }
        args.push(format!(
            "eviction-hard=memory.available<{}Mi,{DISK_EVICTION_HARD}",
            to_mib(reserves.eviction_hard_bytes)
        ));
        if let Some(soft) = reserves.eviction_soft_bytes {
            args.push(format!("eviction-soft=memory.available<{}Mi", to_mib(soft)));
            args.push("eviction-soft-grace-period=memory.available=30s".to_owned());
        }
        args
    }

    /// The least memory a server needs.
    ///
    /// K3s: 1900 MiB, a 2 GiB host less what the kernel and firmware keep. RKE2: the scheduler
    /// places a pod only where its memory request fits in what pods may use, so that must hold the
    /// requests of RKE2's static pods and `CoreDNS` on top of the reserves and the hard eviction
    /// threshold, rounded up to a hundred.
    #[must_use]
    pub const fn min_memory_mib(self) -> u64 {
        match self {
            Self::K3s => K3S_MIN_MEMORY_MIB,
            Self::Rke2 => {
                let own_pods = RKE2_STATIC_PODS_REQUEST_MIB + RKE2_COREDNS_REQUEST_MIB;
                match HostTuning::new(Distribution::Rke2, MemoryPreset::Small).kubelet {
                    Some(r) => {
                        let kept = to_mib(r.system_bytes + r.kube_bytes + r.eviction_hard_bytes);
                        (own_pods + kept).div_ceil(100) * 100
                    }
                    None => own_pods,
                }
            }
        }
    }

    /// The label `ServiceLB` puts on its pods.
    #[must_use]
    pub const fn servicelb_label(self) -> &'static str {
        match self {
            Self::K3s => "svccontroller.k3s.cattle.io/svcname",
            Self::Rke2 => "svccontroller.rke2.cattle.io/svcname",
        }
    }

    /// The UDP port pods on different nodes reach each other through, and what uses it.
    #[must_use]
    pub const fn vxlan(self) -> (u16, PortUse) {
        match self {
            Self::K3s => (8472, PortUse::FlannelVxlan),
            Self::Rke2 => (8472, PortUse::CanalVxlan),
        }
    }

    /// The TCP ports a node listens on, and what for, that must be free before it starts.
    ///
    /// Every node takes 80 and 443: `ServiceLB` gives an ingress's `LoadBalancer` Service a pod on
    /// each node that holds them as host ports, so a request to any node's address reaches the
    /// ingress. A worker runs no API server or supervisor.
    #[must_use]
    pub fn node_ports(self, server: bool) -> Vec<(u16, PortUse)> {
        let mut node = vec![
            (ports::HTTP, PortUse::ServiceLbHttp),
            (ports::HTTPS, PortUse::ServiceLbHttps),
        ];
        if server {
            node.push((ports::API_SERVER, PortUse::KubernetesApi));
            if self == Self::Rke2 {
                node.push((ports::SUPERVISOR, PortUse::Rke2Supervisor));
            }
        }
        node.push((ports::KUBELET, PortUse::Kubelet));
        node
    }

    /// The files of a server, in the order to write them.
    ///
    /// # Errors
    ///
    /// When a file cannot be serialised.
    pub fn server_files(self, options: &Options) -> Result<Vec<HostFile>, PlanError> {
        let mut files = match self {
            Self::K3s => crate::k3s::host_files(options)?,
            Self::Rke2 => crate::rke2::host_files(options)?,
        };
        files.push(self.servicelb_policy()?);
        files.push(self.kubelet_drop_in()?);
        Ok(files)
    }

    /// The kubelet settings that have no command-line flag, as a drop-in in the directory the
    /// distribution passes to `--config-dir`
    /// (<https://docs.k3s.io/installation/configuration#kubelet-configuration-files>).
    fn kubelet_drop_in(self) -> Result<HostFile, PlanError> {
        HostFile::yaml(
            self.paths().kubelet_drop_in.to_owned(),
            "# Written by zeatend; `zeatend apply` writes it again.\n",
            &KubeletDropIn::default(),
        )
    }

    /// The `NetworkPolicy` that lets outside traffic into the `ServiceLB` pods, as a manifest the
    /// server's deploy controller applies.
    ///
    /// `kube-system/default-network-policy` lets in only pods of `kube-system`: RKE2's `cis`
    /// profile adds it, and zeatend adds it on K3s. Without this policy, a `ServiceLB` pod on a
    /// worker gets no outside requests. Each distribution labels the pods with its own prefix.
    fn servicelb_policy(self) -> Result<HostFile, PlanError> {
        let policy = NetworkPolicy {
            metadata: managed("zeatend-servicelb", "kube-system"),
            spec: Some(NetworkPolicySpec {
                pod_selector: Some(LabelSelector {
                    match_expressions: Some(vec![LabelSelectorRequirement {
                        key: self.servicelb_label().to_owned(),
                        operator: "Exists".to_owned(),
                        values: None,
                    }]),
                    match_labels: None,
                }),
                policy_types: Some(vec!["Ingress".to_owned()]),
                ingress: Some(vec![NetworkPolicyIngressRule::default()]),
                egress: None,
            }),
        };
        let path = self.servicelb_policy_path();
        let header = format!(
            "# Written by zeatend; {} applies it on every start.\n",
            self.distribution().title()
        );
        manifest(path, &header, &[policy])
    }

    /// Where [`Self::servicelb_policy`] goes.
    fn servicelb_policy_path(self) -> String {
        format!("{}/zeatend-servicelb-policy.yaml", self.manifests_dir())
    }

    /// The files of a worker.
    ///
    /// # Errors
    ///
    /// When a file cannot be serialised.
    pub fn agent_files(self, tuning: &HostTuning) -> Result<Vec<HostFile>, PlanError> {
        let mut files = match self {
            Self::K3s => crate::k3s::agent_files(tuning)?,
            Self::Rke2 => crate::rke2::agent_files(tuning)?,
        };
        files.push(self.kubelet_drop_in()?);
        Ok(files)
    }

    /// The kernel parameters `protect-kernel-defaults` makes the kubelet check; it refuses to
    /// start when they differ. Every node needs them.
    #[must_use]
    pub fn sysctl(self) -> HostFile {
        HostFile {
            path: self.paths().sysctl_file.to_owned(),
            mode: 0o644,
            content: format!(
                "# Written by zeatend: the kernel parameters {} requires.\n\
                 vm.panic_on_oom=0\nvm.overcommit_memory=1\nkernel.panic=10\nkernel.panic_on_oops=1\n",
                self.distribution().title()
            ),
        }
    }

    /// The drop-in naming the server to join and the token file.
    ///
    /// # Errors
    ///
    /// When the file cannot be serialised.
    pub fn join_file(self, server: &str) -> Result<HostFile, PlanError> {
        RancherConfig {
            server: Some(server.to_owned()),
            token_file: Some(self.paths().join_token_file),
            ..RancherConfig::default()
        }
        .file(self.join_path())
    }

    /// The drop-in naming the node, so a later change of the host name does not register a
    /// second node.
    ///
    /// # Errors
    ///
    /// When the file cannot be serialised.
    pub fn node_name_file(self, name: &str) -> Result<HostFile, PlanError> {
        RancherConfig {
            node_name: Some(name.to_owned()),
            ..RancherConfig::default()
        }
        .file(self.node_name_path())
    }

    /// Where [`Self::node_name_file`] goes.
    #[must_use]
    pub fn node_name_path(self) -> String {
        format!(
            "{}/config.yaml.d/15-node-name.yaml",
            self.distribution().layout().config_dir
        )
    }

    /// The family of the first range of `service-cidr` in the K3s or RKE2 configuration file
    /// `config`; `None` when the file does not set it. The first range is the primary service
    /// network, and the API server's `advertise-address` must be in its family: K3s with
    /// `service-cidr: fd00:43::/112` and an IPv4 address does not start.
    #[must_use]
    pub fn service_family(config: &str) -> Option<IpFamily> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Ranges {
            One(String),
            Many(Vec<String>),
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "kebab-case")]
        struct Services {
            service_cidr: Option<Ranges>,
        }
        let first = match serde_saphyr::from_str::<Services>(config)
            .ok()?
            .service_cidr?
        {
            Ranges::One(ranges) => ranges,
            Ranges::Many(ranges) => ranges.into_iter().next()?,
        };
        Some(if first.split(',').next()?.contains(':') {
            IpFamily::V6
        } else {
            IpFamily::V4
        })
    }

    /// The drop-in naming the addresses the node registers with, so it does not pick a temporary
    /// IPv6 address. With `interface` (`network.interface`), the node registers with its
    /// addresses (`internal`), the default-route addresses that are on another interface are its
    /// external ones (`external`), and K3s runs flannel over it
    /// (`flannel-iface`, <https://docs.k3s.io/cli/server>). `None` when there is nothing to write: no
    /// interface, and the host's addresses could not be read.
    ///
    /// A server with `interface` also advertises its first address on it in the family of the
    /// primary service network (`advertise-address`): `services` when the configuration sets
    /// `service-cidr`, else IPv4 when the node has an IPv4 address, as K3s then takes
    /// `10.43.0.0/16`, and IPv6 when it has none, as K3s then takes `fd00:43::/112`. Without it,
    /// the API server advertises `node-external-ip`, and the `kubernetes` Service sends the pods to
    /// the public addresses (<https://docs.k3s.io/cli/server>,
    /// <https://docs.rke2.io/reference/server_config>). An agent takes no such flag.
    ///
    /// # Errors
    ///
    /// When the file cannot be serialised.
    pub fn node_ip_file(
        self,
        role: Role,
        services: Option<IpFamily>,
        interface: Option<&str>,
        internal: &[String],
        external: &[String],
    ) -> Result<Option<HostFile>, PlanError> {
        if interface.is_none() && internal.is_empty() {
            return Ok(None);
        }
        let family = |a: &String| {
            a.parse::<std::net::IpAddr>().ok().map(|ip| {
                if ip.is_ipv6() {
                    IpFamily::V6
                } else {
                    IpFamily::V4
                }
            })
        };
        let services = services.unwrap_or_else(|| {
            if internal.iter().any(|a| family(a) == Some(IpFamily::V4)) {
                IpFamily::V4
            } else {
                IpFamily::V6
            }
        });
        let advertise_address = interface
            .filter(|_| role == Role::Server)
            .and_then(|_| internal.iter().find(|a| family(a) == Some(services)))
            .cloned();
        RancherConfig {
            node_ip: internal.to_vec(),
            node_external_ip: external.to_vec(),
            advertise_address,
            flannel_iface: interface.filter(|_| self == Self::K3s).map(str::to_owned),
            ..RancherConfig::default()
        }
        .file(self.node_ip_path())
        .map(Some)
    }

    /// On an RKE2 server, the chart values that run Canal's flannel over `interface`, as a
    /// manifest the server's deploy controller applies
    /// (<https://docs.rke2.io/networking/basic_network_options>). The value holds for every node
    /// of the cluster: the chart passes it to the Canal `DaemonSet` (`FLANNELD_IFACE`). `None` on
    /// K3s, which takes the interface per node, and without an interface.
    ///
    /// Without an interface on a server where zeatend wrote the manifest before (`written`), the
    /// manifest stays with a blank interface, which is the default route. The deploy controller
    /// does not delete a resource when its manifest goes
    /// (<https://docs.rke2.io/install/packaged_components>), so a removed manifest leaves the old
    /// interface in the cluster.
    ///
    /// # Errors
    ///
    /// When the manifest cannot be serialised.
    pub fn canal_config(
        self,
        interface: Option<&str>,
        written: bool,
    ) -> Result<Option<HostFile>, PlanError> {
        #[derive(Serialize)]
        struct Values<'a> {
            flannel: Flannel<'a>,
        }
        #[derive(Serialize)]
        struct Flannel<'a> {
            iface: &'a str,
        }
        let Some(interface) = self.canal_iface(interface, written) else {
            return Ok(None);
        };
        let values = serde_saphyr::to_string(&Values {
            flannel: Flannel { iface: interface },
        })
        .map_err(|e| PlanError::HostFile {
            path: Self::canal_config_path(),
            reason: e.to_string(),
        })?;
        let config = HelmChartConfig {
            api_version: "helm.cattle.io/v1",
            kind: "HelmChartConfig",
            metadata: managed("rke2-canal", "kube-system"),
            spec: HelmChartConfigSpec {
                values_content: values,
            },
        };
        manifest(
            Self::canal_config_path(),
            crate::registry::HEADER,
            &[config],
        )
        .map(Some)
    }

    /// The interface [`Self::canal_config`] gives Canal: `interface`, or blank (the default
    /// route) once zeatend wrote the manifest. `None` when there is no manifest: on K3s, and on
    /// RKE2 without an interface.
    #[must_use]
    pub fn canal_iface(self, interface: Option<&str>, written: bool) -> Option<&str> {
        if self != Self::Rke2 {
            return None;
        }
        interface.or_else(|| written.then_some(""))
    }

    /// Where [`Self::canal_config`] goes.
    #[must_use]
    pub fn canal_config_path() -> String {
        format!("{}/zeatend-canal-config.yaml", crate::rke2::MANIFESTS_DIR)
    }

    /// Where [`Self::node_ip_file`] goes.
    #[must_use]
    pub fn node_ip_path(self) -> String {
        format!(
            "{}/config.yaml.d/20-node-ip.yaml",
            self.distribution().layout().config_dir
        )
    }

    /// Where [`Self::join_file`] goes.
    #[must_use]
    pub fn join_path(self) -> String {
        format!(
            "{}/config.yaml.d/10-join.yaml",
            self.distribution().layout().config_dir
        )
    }

    /// What zeatend and zeabur-installer leave on every node of this distribution, and on every
    /// server. Each distribution's `footprint` adds its own files.
    pub(crate) fn footprint(self, role: Role, joined: bool) -> Vec<Remove> {
        let layout = self.distribution().layout();
        let mut paths = vec![
            layout.state_dir.to_owned(),
            crate::installer::RANCHER_STATE_DIR.to_owned(),
            self.paths().sysctl_file.to_owned(),
            INOTIFY_SYSCTL_FILE.to_owned(),
            format!("{}/config.yaml", layout.config_dir),
            self.node_name_path(),
            self.node_ip_path(),
            self.paths().kubelet_drop_in.to_owned(),
            KUBELET_LOGIND_CONF.to_owned(),
            APPARMOR_PROFILE.to_owned(),
            crate::longhorn::MODULES_FILE.to_owned(),
            crate::longhorn::MULTIPATH_FILE.to_owned(),
        ];
        if role == Role::Server {
            paths.push(self.servicelb_policy_path());
        }
        if joined {
            paths.extend([
                self.join_path(),
                self.paths().join_token_file.to_owned(),
                crate::installer::join_token_file(self),
            ]);
        }
        paths
            .into_iter()
            .map(Remove::Tree)
            .chain(crate::registry::footprint(self.distribution(), role))
            .chain([Remove::EmptyDir(parent(layout.state_dir))])
            .collect()
    }
}

/// A file zeatend owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFile {
    /// Absolute path.
    pub path: String,
    /// Unix mode.
    pub mode: u32,
    /// Exact content.
    pub content: String,
}

impl HostFile {
    /// `value` as YAML after `header`, readable by root only. Long strings stay on one line.
    pub(crate) fn yaml<T: Serialize>(
        path: String,
        header: &str,
        value: &T,
    ) -> Result<Self, PlanError> {
        let options = serde_saphyr::ser_options! { prefer_block_scalars: false };
        let yaml = serde_saphyr::to_string_with_options(value, options).map_err(|e| {
            PlanError::HostFile {
                path: path.clone(),
                reason: e.to_string(),
            }
        })?;
        Ok(Self {
            path,
            mode: 0o600,
            content: format!("{header}{yaml}"),
        })
    }
}

/// A manifest of `objects`, one JSON document each, that the server's deploy controller applies.
pub(crate) fn manifest<T: Serialize>(
    path: String,
    header: &str,
    objects: &[T],
) -> Result<HostFile, PlanError> {
    let documents = objects
        .iter()
        .map(|object| {
            let json = serde_json::to_string(object).map_err(|e| PlanError::HostFile {
                path: path.clone(),
                reason: e.to_string(),
            })?;
            Ok(format!("---\n{json}\n"))
        })
        .collect::<Result<String, PlanError>>()?;
    let content = header.to_owned() + &documents;
    Ok(HostFile {
        path,
        mode: 0o600,
        content,
    })
}

/// Metadata of an object that zeatend manages.
pub(crate) fn managed(name: &str, namespace: &str) -> ObjectMeta {
    ObjectMeta {
        name: Some(name.to_owned()),
        namespace: Some(namespace.to_owned()),
        labels: Some(BTreeMap::from([(
            "app.kubernetes.io/managed-by".to_owned(),
            crate::plan::MANAGER.to_owned(),
        )])),
        ..ObjectMeta::default()
    }
}

/// A component that K3s or RKE2 packages: the manifest the server deploys it from, and the item
/// of a list setting in the server's configuration that turns it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packaged {
    /// The manifest in the manifests directory, without `.yaml`; it names the Addon.
    pub manifest: &'static str,
    /// The list setting, such as `disable`.
    pub setting: Setting,
    /// The item of `setting` that turns the component off.
    pub item: &'static str,
}

/// A list setting of the K3s or RKE2 configuration that turns packaged components off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// `disable`: manifests the server does not deploy.
    Disable,
    /// RKE2's `ingress-controller`.
    IngressController,
}

/// Server settings from the configuration and the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Extra API server certificate names.
    pub tls_san: Vec<String>,
    /// The host's memory settings.
    pub tuning: HostTuning,
    /// K3s only: an earlier install turned flannel off for a network plugin of its own, which
    /// zeatend keeps.
    pub own_network: bool,
    /// K3s only: the first server starts embedded etcd (`cluster-init`) instead of `SQLite`.
    pub cluster_init: bool,
    /// Packaged components that the configuration turns off.
    pub disable: Vec<Component>,
    /// The JWT issuers the API server trusts.
    pub api_server: ApiServer,
}

/// The keys zeatend writes in a K3s or RKE2 configuration file.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct RancherConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) token_file: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cluster_init: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) node_name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) node_ip: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) node_external_ip: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) advertise_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) flannel_iface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) profile: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) protect_kernel_defaults: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) secrets_encryption: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) write_kubeconfig_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) enable_servicelb: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) flannel_backend: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) disable_network_policy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) audit_policy_file: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) kube_apiserver_arg: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) kube_apiserver_extra_mount: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) kube_controller_manager_arg: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) kubelet_arg: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) control_plane_resource_requests: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) ingress_controller: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) disable: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tls_san: Vec<String>,
}

impl RancherConfig {
    /// Adds the settings that turn off the components in `disable`.
    pub(crate) fn turn_off(&mut self, distribution: Distribution, disable: &[Component]) {
        for packaged in disable.iter().filter_map(|c| distribution.packaged(*c)) {
            match packaged.setting {
                Setting::Disable => self.disable.push(packaged.item),
                Setting::IngressController => self.ingress_controller.push(packaged.item),
            }
        }
    }

    /// The configuration as a file at `path`.
    pub(crate) fn file(&self, path: String) -> Result<HostFile, PlanError> {
        HostFile::yaml(path, HEADER, self)
    }
}

/// A `HelmChartConfig` of the Helm controller in K3s and RKE2: values for a packaged chart.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HelmChartConfig {
    api_version: &'static str,
    kind: &'static str,
    metadata: ObjectMeta,
    spec: HelmChartConfigSpec,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HelmChartConfigSpec {
    values_content: String,
}

/// The list settings zeatend reads from the K3s or RKE2 configuration of an earlier install.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ListSettings {
    #[serde(default)]
    disable: Items,
    #[serde(default)]
    ingress_controller: Items,
    #[serde(default)]
    kube_apiserver_arg: Items,
}

impl ListSettings {
    fn items(&self, setting: Setting) -> Vec<String> {
        match setting {
            Setting::Disable => self.disable.list(),
            Setting::IngressController => self.ingress_controller.list(),
        }
    }
}

/// The items of a list setting, which a configuration writes as a list or a comma-separated
/// string.
#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
enum Items {
    List(Vec<String>),
    Text(String),
    #[default]
    None,
}

impl Items {
    fn list(&self) -> Vec<String> {
        let items: Vec<String> = match self {
            Self::List(items) => items.clone(),
            Self::Text(items) => items.split(',').map(|i| i.trim().to_owned()).collect(),
            Self::None => Vec::new(),
        };
        items.into_iter().filter(|item| !item.is_empty()).collect()
    }
}

/// The packaged components that the K3s or RKE2 configuration `config` of an earlier install
/// turns off, for zeatend's `disable`.
///
/// zeabur-installer turns off Traefik, metrics-server and K3s's `local-storage`, as the Zeabur
/// Catalog installs its own; turning them on again would give two of each.
///
/// # Errors
///
/// When the configuration does not parse, or turns off a component zeatend cannot name.
pub fn disabled_components(
    distribution: Distribution,
    config: &str,
) -> Result<Vec<Component>, PlanError> {
    let settings: ListSettings =
        serde_saphyr::from_str(config).map_err(|e| PlanError::Config(e.to_string()))?;
    let table: Vec<(Component, Packaged)> = Component::ALL
        .into_iter()
        .filter_map(|c| Some((c, distribution.packaged(c)?)))
        .collect();
    let mut off = Vec::new();
    for setting in [Setting::Disable, Setting::IngressController] {
        if !table.iter().any(|(_, p)| p.setting == setting) {
            continue;
        }
        for item in settings.items(setting) {
            let (component, _) = table
                .iter()
                .find(|(_, p)| p.setting == setting && p.item == item)
                .ok_or_else(|| {
                    PlanError::Config(format!(
                        "{}: zeatend has no component for {item}",
                        setting.key()
                    ))
                })?;
            off.push(*component);
        }
    }
    Ok(Component::ALL
        .into_iter()
        .filter(|c| off.contains(c))
        .collect())
}

/// The authentication file that the K3s or RKE2 configuration `config` passes to the API server.
///
/// A file left on disk after `apiServer.authenticationConfig` was removed is not passed, so it is
/// not used.
///
/// # Errors
///
/// When the configuration does not parse.
pub fn authentication_config(config: &str) -> Result<Option<String>, PlanError> {
    let settings: ListSettings =
        serde_saphyr::from_str(config).map_err(|e| PlanError::Config(e.to_string()))?;
    Ok(settings
        .kube_apiserver_arg
        .list()
        .into_iter()
        .find_map(|arg| {
            arg.strip_prefix("authentication-config=")
                .map(str::to_owned)
        }))
}

impl Setting {
    /// Its key in the configuration file.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::IngressController => "ingress-controller",
        }
    }
}

/// The items of the API's list of objects.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ObjectList<T> {
    /// The objects.
    #[serde(default = "Vec::new")]
    pub items: Vec<T>,
}

/// The fields zeatend reads of a K3s or RKE2 `Addon` (`addons.k3s.cattle.io`), the record of a
/// manifest the server deployed.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Addon {
    /// Its name.
    #[serde(default)]
    pub metadata: ObjectMeta,
    /// Its manifest.
    #[serde(default)]
    pub spec: AddonSpec,
}

/// The spec of an [`Addon`].
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AddonSpec {
    /// The path of the manifest.
    #[serde(default)]
    pub source: String,
}

/// The fields zeatend reads of a `HelmChart` (`helmcharts.helm.cattle.io`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct HelmChart {
    /// Its name and the annotation naming the manifest that made it.
    #[serde(default)]
    pub metadata: ObjectMeta,
}

/// The objects that the server has not removed yet for the components in `disable`.
///
/// The result has `addon/<name>` and `helmchart/<name>` items. `addons` and `charts` are the
/// Addons and the `HelmCharts` in `kube-system`; `exists` tells whether a file
/// exists on the host.
///
/// The server keeps an Addon for each manifest, with the checksum of the manifest, and applies a
/// manifest only when its checksum changes. To turn a component off, K3s deletes the manifest,
/// and RKE2 empties the manifest of an ingress controller. The server then deletes the
/// `HelmCharts` that the manifest made, which uninstalls them, and K3s also deletes the Addon.
///
/// When the server restarts before the removal completes and `disable` turns the component on
/// again, the Addon of a deleted manifest gets the checksum again while the uninstall deletes the
/// `HelmChart`. The server then does not apply the manifest again, and the component does not
/// come back. An Addon whose manifest exists has the checksum of the emptied manifest, which
/// changes when the component is turned on again.
#[must_use]
pub fn left_to_remove(
    rancher: Rancher,
    disable: &[Component],
    addons: &[Addon],
    charts: &[HelmChart],
    exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let manifests = rancher.manifests_dir();
    let names: Vec<&str> = disable
        .iter()
        .filter_map(|c| Some(Distribution::from(rancher).packaged(*c)?.manifest))
        .collect();
    let name = |metadata: &ObjectMeta| metadata.name.clone().unwrap_or_default();
    let addons = addons.iter().filter(|addon| {
        let source = &addon.spec.source;
        !exists(source)
            && names.iter().any(|name| {
                *source == format!("{manifests}/{name}.yaml")
                    || source.starts_with(&format!("{manifests}/{name}/"))
            })
    });
    let charts = charts.iter().filter(|chart| {
        chart
            .metadata
            .annotations
            .as_ref()
            .and_then(|a| a.get("objectset.rio.cattle.io/owner-name"))
            .is_some_and(|owner| names.contains(&owner.as_str()))
    });
    addons
        .map(|addon| format!("addon/{}", name(&addon.metadata)))
        .chain(charts.map(|chart| format!("helmchart/{}", name(&chart.metadata))))
        .collect()
}

pub(crate) const HEADER: &str = "# Written by zeatend; `zeatend apply` writes it again.\n\
                      # Put your own settings in config.yaml.d/90-local.yaml instead of editing this file.\n";

/// The audit policy: metadata only, so Secret values stay out of the log; routine reads and
/// requests from nodes are not kept.
pub(crate) const AUDIT_POLICY: &str = r#"# Written by zeatend.
apiVersion: audit.k8s.io/v1
kind: Policy
omitStages: [RequestReceived]
rules:
  - level: Metadata
    resources:
      - group: ""
        resources: [secrets]
  - level: None
    nonResourceURLs: [/healthz*, /livez*, /readyz*, /version]
  - level: None
    userGroups: [system:nodes]
  - level: None
    users: [system:apiserver, system:kube-controller-manager, system:kube-scheduler, system:kube-proxy]
  - level: None
    verbs: [get, list, watch]
  - level: None
    resources:
      - group: ""
        resources: [events]
      - group: events.k8s.io
        resources: [events]
      - group: coordination.k8s.io
        resources: [leases]
      - group: authentication.k8s.io
        resources: [tokenreviews]
      - group: authorization.k8s.io
        resources: [subjectaccessreviews]
  - level: Metadata
"#;

/// The kubelet settings every node gets: a fork bomb in one pod cannot take the node's process
/// table, an idle exec or log stream closes after five minutes, and the port serves only the cipher
/// suites the CIS benchmark allows.
const KUBELET_ARGS: [&str; 3] = [
    "pod-max-pids=4096",
    "streaming-connection-idle-timeout=5m",
    "tls-cipher-suites=TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,\
     TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,\
     TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305,\
     TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305",
];

/// The fields zeatend sets of a `KubeletConfiguration`
/// (<https://kubernetes.io/docs/reference/config-api/kubelet-config.v1beta1/>).
///
/// A shutdown of the host stops the pods as a deletion does. The periods are the example of
/// <https://kubernetes.io/docs/concepts/cluster-administration/node-shutdown/#graceful-node-shutdown>:
/// 20 seconds for regular pods, then 10 for critical pods. With more than 30 seconds the kubelet
/// cannot take the logind lock on Ubuntu with the default `unattended-upgrades`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KubeletDropIn {
    /// `kubelet.config.k8s.io/v1beta1`.
    pub api_version: String,
    /// `KubeletConfiguration`.
    pub kind: String,
    /// How long a shutdown of the host waits for the pods.
    pub shutdown_grace_period: String,
    /// The part of [`Self::shutdown_grace_period`] kept for critical pods.
    pub shutdown_grace_period_critical_pods: String,
}

impl Default for KubeletDropIn {
    fn default() -> Self {
        Self {
            api_version: "kubelet.config.k8s.io/v1beta1".to_owned(),
            kind: "KubeletConfiguration".to_owned(),
            shutdown_grace_period: "30s".to_owned(),
            shutdown_grace_period_critical_pods: "10s".to_owned(),
        }
    }
}

/// What the kubelet writes when logind's `InhibitDelayMaxSec` is less than its shutdown period
/// (`OverrideInhibitDelay` in `pkg/kubelet/nodeshutdown/systemd/inhibit_linux.go`).
pub const KUBELET_LOGIND_CONF: &str = "/etc/systemd/logind.conf.d/99-kubelet.conf";

/// The disk thresholds K3s sets for the kubelet; the flag replaces the whole map, so they are kept.
const DISK_EVICTION_HARD: &str = "nodefs.available<5%,imagefs.available<5%";

/// RKE2's `control-plane-resource-requests` for etcd and kube-controller-manager.
pub(crate) fn control_plane_requests() -> Vec<String> {
    vec![
        format!("etcd-memory={RKE2_ETCD_REQUEST_MIB}Mi"),
        format!("kube-controller-manager-memory={RKE2_CONTROLLER_MANAGER_REQUEST_MIB}Mi"),
    ]
}

/// The annotation on the `rke2-canal` pod template that names the interface its pods read.
///
/// The chart passes `flannel.iface` to the pods through a `ConfigMap`, which they read only when
/// they start, and nothing in the chart rolls them when it changes.
pub const CANAL_IFACE_ANNOTATION: &str = "zeatend.zeabur.com/canal-iface";

/// The merge patch that rolls the `rke2-canal` `DaemonSet` onto `iface`; `None` when its pod
/// template's [`CANAL_IFACE_ANNOTATION`] (`annotation`) already names it.
#[must_use]
pub fn canal_rollout(annotation: Option<&str>, iface: &str) -> Option<String> {
    (annotation != Some(iface)).then(|| {
        serde_json::json!({
            "spec": {"template": {"metadata": {"annotations": {CANAL_IFACE_ANNOTATION: iface}}}}
        })
        .to_string()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn inotify_watches_are_raised_to_the_minimum_and_never_lowered() {
        let line = "fs.inotify.max_user_watches=524288\n";
        for (host, raised) in [(0, true), (8192, true), (524_288, true), (1_048_576, false)] {
            let file = inotify_sysctl(host);
            assert!(
                file.content
                    .contains("fs.inotify.max_user_instances=1024\n"),
                "{host}"
            );
            assert_eq!(file.content.contains(line), raised, "{host}");
        }
    }

    #[test]
    fn servers_and_workers_stop_their_pods_when_the_host_shuts_down() {
        for rancher in Rancher::ALL {
            let tuning = HostTuning::new(rancher.into(), MemoryPreset::Medium);
            let options = Options {
                tls_san: Vec::new(),
                tuning,
                own_network: false,
                cluster_init: false,
                disable: Vec::new(),
                api_server: ApiServer::default(),
            };
            for files in [
                rancher.server_files(&options).unwrap(),
                rancher.agent_files(&tuning).unwrap(),
            ] {
                let file = files
                    .iter()
                    .find(|f| f.path == rancher.paths().kubelet_drop_in)
                    .unwrap();
                assert_eq!(
                    std::path::Path::new(&file.path).extension(),
                    Some("conf".as_ref())
                );
                let config: Value = serde_saphyr::from_str(&file.content).unwrap();
                assert_eq!(config["kind"], "KubeletConfiguration");
                assert_eq!(config["shutdownGracePeriod"], "30s");
                assert_eq!(config["shutdownGracePeriodCriticalPods"], "10s");
            }
        }
    }

    #[test]
    fn a_server_gets_the_servicelb_policy_as_a_manifest() {
        for rancher in Rancher::ALL {
            let tuning = HostTuning::new(rancher.into(), MemoryPreset::Medium);
            let options = Options {
                tls_san: Vec::new(),
                tuning,
                own_network: false,
                cluster_init: false,
                disable: Vec::new(),
                api_server: ApiServer::default(),
            };
            let file = rancher
                .server_files(&options)
                .unwrap()
                .into_iter()
                .find(|f| f.path.ends_with("/zeatend-servicelb-policy.yaml"))
                .unwrap();
            assert!(file.path.starts_with(rancher.manifests_dir()));
            assert_eq!(file.mode, 0o600);
            let policy: Value = serde_saphyr::from_str(&file.content).unwrap();
            assert_eq!(policy["kind"], "NetworkPolicy");
            assert_eq!(
                policy["spec"]["podSelector"]["matchExpressions"][0]["key"],
                rancher.servicelb_label()
            );
            assert_eq!(
                policy["metadata"]["labels"]["app.kubernetes.io/managed-by"],
                crate::plan::MANAGER
            );
            assert!(
                rancher
                    .agent_files(&tuning)
                    .unwrap()
                    .iter()
                    .all(|f| !f.path.ends_with("/zeatend-servicelb-policy.yaml"))
            );
        }
    }

    #[test]
    fn the_minimum_holds_the_reserves_of_a_host_that_has_it() {
        for distribution in Rancher::ALL {
            let min = distribution.min_memory_mib();
            let reserves = HostTuning::new(distribution.into(), MemoryPreset::of(min))
                .kubelet
                .unwrap();
            let kept =
                to_mib(reserves.system_bytes + reserves.kube_bytes + reserves.eviction_hard_bytes);
            assert!(min > kept, "{distribution:?}");
            assert_eq!(min % 100, 0);
        }
        assert_eq!(Rancher::K3s.min_memory_mib(), 1900);
    }

    #[test]
    fn the_memory_threshold_keeps_the_disk_thresholds_k3s_sets() {
        for distribution in Rancher::ALL {
            for (tier, server) in [
                (MemoryPreset::Small, true),
                (MemoryPreset::Medium, true),
                (MemoryPreset::Medium, false),
            ] {
                let args =
                    Rancher::kubelet_args(&HostTuning::new(distribution.into(), tier), server);
                let hard = args
                    .iter()
                    .find_map(|a| a.strip_prefix("eviction-hard="))
                    .unwrap();
                for threshold in [
                    "memory.available<",
                    "nodefs.available<5%",
                    "imagefs.available<5%",
                ] {
                    assert!(hard.contains(threshold), "{distribution:?}: {hard}");
                }
            }
        }
    }

    #[test]
    fn the_audit_policy_keeps_every_secret_request_first_and_never_bodies() {
        let policy: Value = serde_saphyr::from_str(AUDIT_POLICY).unwrap();
        let rules = policy["rules"].as_array().unwrap();
        assert_eq!(
            rules[0],
            serde_json::json!({"level": "Metadata",
                               "resources": [{"group": "", "resources": ["secrets"]}]})
        );
        assert!(
            rules
                .iter()
                .all(|r| ["None", "Metadata"].contains(&r["level"].as_str().unwrap()))
        );
    }

    #[test]
    fn join_files_name_the_server_and_the_node_addresses() {
        for d in Rancher::ALL {
            let join = d.join_file("https://10.0.0.5:6443").unwrap();
            let value: Value = serde_saphyr::from_str(&join.content).unwrap();
            assert_eq!(value["server"], "https://10.0.0.5:6443");
            assert_eq!(value["token-file"], d.paths().join_token_file);
            assert_eq!(join.mode, 0o600);
            assert!(join.path.starts_with(d.distribution().layout().config_dir));
            let ip = d
                .node_ip_file(
                    Role::Server,
                    None,
                    None,
                    &["10.0.0.6".to_owned(), "fd00::6".to_owned()],
                    &[],
                )
                .unwrap()
                .unwrap();
            let value: Value = serde_saphyr::from_str(&ip.content).unwrap();
            assert_eq!(
                value,
                serde_json::json!({"node-ip": ["10.0.0.6", "fd00::6"]})
            );
            assert_eq!(
                d.node_ip_file(Role::Server, None, None, &[], &[]).unwrap(),
                None
            );
        }
    }

    #[test]
    fn the_interface_carries_the_node_addresses_and_the_pod_network() {
        let internal = ["10.0.0.6".to_owned()];
        let external = ["203.0.113.6".to_owned()];
        let k3s = Rancher::K3s
            .node_ip_file(Role::Worker, None, Some("eth1"), &internal, &external)
            .unwrap()
            .unwrap();
        let value: Value = serde_saphyr::from_str(&k3s.content).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "node-ip": ["10.0.0.6"],
                "node-external-ip": ["203.0.113.6"],
                "flannel-iface": "eth1",
            })
        );
        // RKE2 sets Canal's interface for the whole cluster, in a manifest of the server.
        let rke2 = Rancher::Rke2
            .node_ip_file(Role::Worker, None, Some("eth1"), &internal, &external)
            .unwrap()
            .unwrap();
        let value: Value = serde_saphyr::from_str(&rke2.content).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"node-ip": ["10.0.0.6"], "node-external-ip": ["203.0.113.6"]})
        );
        let canal = Rancher::Rke2
            .canal_config(Some("eth1"), false)
            .unwrap()
            .unwrap();
        assert_eq!(
            canal.path,
            "/var/lib/rancher/rke2/server/manifests/zeatend-canal-config.yaml"
        );
        assert!(canal.content.starts_with(crate::registry::HEADER));
        let documents: Vec<Value> = canal
            .content
            .split("---\n")
            .skip(1)
            .map(|d| serde_json::from_str(d).unwrap())
            .collect();
        assert_eq!(
            documents,
            [serde_json::json!({
                "apiVersion": "helm.cattle.io/v1",
                "kind": "HelmChartConfig",
                "metadata": {
                    "name": "rke2-canal",
                    "namespace": "kube-system",
                    "labels": {"app.kubernetes.io/managed-by": "zeatend"},
                },
                "spec": {"valuesContent": "flannel:\n  iface: eth1\n"},
            })]
        );
        assert_eq!(
            Rancher::K3s.canal_config(Some("eth1"), false).unwrap(),
            None
        );
        assert_eq!(Rancher::K3s.canal_config(None, true).unwrap(), None);
        assert_eq!(Rancher::Rke2.canal_config(None, false).unwrap(), None);
        // Once written, the manifest stays and sets the default route back.
        let reset = Rancher::Rke2.canal_config(None, true).unwrap().unwrap();
        assert!(
            reset
                .content
                .contains(r#""valuesContent":"flannel:\n  iface: \"\"\n""#),
            "{}",
            reset.content
        );
        // An interface without a readable address still writes the CNI interface.
        assert!(
            Rancher::K3s
                .node_ip_file(Role::Worker, None, Some("eth1"), &[], &[])
                .unwrap()
                .unwrap()
                .content
                .contains("flannel-iface: eth1")
        );
    }

    #[test]
    fn canal_rolls_only_when_its_pods_started_with_another_interface() {
        #[derive(Deserialize)]
        struct Patch {
            spec: PatchSpec,
        }
        #[derive(Deserialize)]
        struct PatchSpec {
            template: PatchTemplate,
        }
        #[derive(Deserialize)]
        struct PatchTemplate {
            metadata: ObjectMeta,
        }
        assert_eq!(Rancher::Rke2.canal_iface(Some("wg0"), false), Some("wg0"));
        assert_eq!(Rancher::Rke2.canal_iface(None, true), Some(""));
        assert_eq!(Rancher::Rke2.canal_iface(None, false), None);
        assert_eq!(Rancher::K3s.canal_iface(Some("wg0"), true), None);

        assert_eq!(canal_rollout(Some("wg0"), "wg0"), None);
        for (started, iface) in [(None, "wg0"), (Some("eth1"), "wg0"), (Some("wg0"), "")] {
            let patch: Patch =
                serde_json::from_str(&canal_rollout(started, iface).unwrap()).unwrap();
            let annotations = patch.spec.template.metadata.annotations.unwrap();
            assert_eq!(
                annotations.get(CANAL_IFACE_ANNOTATION).map(String::as_str),
                Some(iface)
            );
        }
    }

    #[test]
    fn a_server_on_an_interface_advertises_its_address_in_the_family_of_the_services() {
        #[derive(Deserialize)]
        #[serde(rename_all = "kebab-case")]
        struct NodeIp {
            advertise_address: Option<String>,
        }
        let advertised = |role, services, interface, internal: &[&str]| {
            let internal: Vec<String> = internal.iter().map(|a| (*a).to_owned()).collect();
            let file = Rancher::Rke2
                .node_ip_file(role, services, interface, &internal, &[])
                .unwrap()
                .unwrap();
            serde_saphyr::from_str::<NodeIp>(&file.content)
                .unwrap()
                .advertise_address
        };
        let both = ["fd00::6", "10.0.0.6"];
        assert_eq!(
            advertised(Role::Server, None, Some("wg0"), &both).as_deref(),
            Some("10.0.0.6")
        );
        assert_eq!(
            advertised(Role::Server, Some(IpFamily::V6), Some("wg0"), &both).as_deref(),
            Some("fd00::6")
        );
        // K3s gives a node without IPv4 an IPv6 service network.
        assert_eq!(
            advertised(Role::Server, None, Some("wg0"), &["fd00::6"]).as_deref(),
            Some("fd00::6")
        );
        // No address in the family leaves the choice to the distribution.
        assert_eq!(
            advertised(Role::Server, Some(IpFamily::V4), Some("wg0"), &["fd00::6"]),
            None
        );
        assert_eq!(advertised(Role::Server, None, None, &["10.0.0.6"]), None);
        assert_eq!(
            advertised(Role::Worker, None, Some("wg0"), &["10.0.0.6"]),
            None
        );
    }

    #[test]
    fn the_first_service_range_gives_the_family() {
        assert_eq!(Rancher::service_family("node-name: a\n"), None);
        assert_eq!(Rancher::service_family("not: [yaml"), None);
        assert_eq!(
            Rancher::service_family("service-cidr: 10.43.0.0/16\n"),
            Some(IpFamily::V4)
        );
        assert_eq!(
            Rancher::service_family("service-cidr: fd00:43::/112,10.43.0.0/16\n"),
            Some(IpFamily::V6)
        );
        assert_eq!(
            Rancher::service_family("service-cidr:\n  - 10.43.0.0/16\n  - fd00:43::/112\n"),
            Some(IpFamily::V4)
        );
    }

    #[test]
    fn names_that_yaml_1_1_reads_as_booleans_or_numbers_stay_strings() {
        // K3s and RKE2 read their configuration with YAML 1.1.
        for name in ["on", "yes", "001"] {
            let file = Rancher::K3s.node_name_file(name).unwrap();
            assert!(
                file.content
                    .ends_with(&format!("\nnode-name: \"{name}\"\n")),
                "{}",
                file.content
            );
        }
    }

    #[test]
    fn only_rke2_listens_on_a_separate_supervisor_port() {
        let has = |d: Rancher, port| d.node_ports(true).iter().any(|(p, _)| *p == port);
        assert!(has(Rancher::Rke2, 9345));
        assert!(!has(Rancher::K3s, 9345));
        for d in Rancher::ALL {
            assert!(has(d, d.join_port()));
            assert!(!d.node_ports(false).iter().any(|(p, _)| *p == 6443));
        }
    }

    #[test]
    fn containerds_profile_keeps_its_name_and_lets_stacked_containers_signal_each_other() {
        let profile = apparmor_profile();
        let name = profile.path.rsplit('/').next().unwrap();
        assert!(
            profile
                .content
                .contains(&format!("\nprofile {name} flags="))
        );
        for rule in [
            "signal (send,receive)",
            "ptrace (trace,tracedby,read,readby)",
        ] {
            assert!(
                profile
                    .content
                    .contains(&format!("  {rule} peer={name}//&unconfined,\n")),
                "{rule}"
            );
        }
    }

    #[test]
    fn an_earlier_install_reads_back_as_the_components_it_turned_off() {
        use crate::config::Component;
        for distribution in [Distribution::K3s, Distribution::Rke2] {
            let packaged: Vec<Component> = Component::ALL
                .into_iter()
                .filter(|c| distribution.packaged(*c).is_some())
                .collect();
            let mut config = RancherConfig::default();
            config.turn_off(distribution, &packaged);
            let config = config.file(String::new()).unwrap().content;
            assert_eq!(
                disabled_components(distribution, &config).unwrap(),
                packaged,
                "{distribution:?}"
            );
        }
        // What zeabur-installer v0.2.0 writes.
        assert_eq!(
            disabled_components(
                Distribution::K3s,
                "disable: traefik, local-storage, metrics-server\n"
            )
            .unwrap(),
            Component::ALL
        );
        assert_eq!(
            disabled_components(
                Distribution::Rke2,
                "ingress-controller: none\ndisable:\n  - rke2-metrics-server\n"
            )
            .unwrap(),
            [Component::Traefik, Component::MetricsServer]
        );
        assert_eq!(
            disabled_components(
                Distribution::K3s,
                "{}
"
            )
            .unwrap(),
            []
        );
        assert!(disabled_components(Distribution::K3s, "disable: [servicelb]\n").is_err());
        assert!(disabled_components(Distribution::Rke2, "disable: [traefik]\n").is_err());
        // zeatend writes the setting again and would deploy Traefik instead.
        assert!(
            disabled_components(Distribution::Rke2, "ingress-controller: ingress-nginx\n").is_err()
        );
    }

    #[test]
    fn the_authentication_file_is_the_one_the_api_server_is_given() {
        for rancher in Rancher::ALL {
            let config = |api_server: ApiServer| {
                let options = Options {
                    tls_san: Vec::new(),
                    tuning: HostTuning::new(rancher.into(), MemoryPreset::Medium),
                    own_network: false,
                    cluster_init: false,
                    disable: Vec::new(),
                    api_server,
                };
                let main = format!("{}/config.yaml", rancher.distribution().layout().config_dir);
                rancher
                    .server_files(&options)
                    .unwrap()
                    .into_iter()
                    .find(|f| f.path == main)
                    .unwrap()
                    .content
            };
            let path = crate::authentication::path(match rancher {
                Rancher::K3s => crate::k3s::AUTHENTICATION_DIR,
                Rancher::Rke2 => crate::rke2::AUTHENTICATION_DIR,
            });
            assert_eq!(
                authentication_config(&config(crate::authentication::example())).unwrap(),
                Some(path)
            );
            // After the configuration is removed the file may stay on disk, but no flag names it.
            assert_eq!(
                authentication_config(&config(ApiServer::default())).unwrap(),
                None
            );
        }
    }

    fn list<T: serde::de::DeserializeOwned>(value: Value) -> ObjectList<T> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn left_to_remove_are_the_turned_off_manifests_addons_and_charts() {
        let addon = |name: &str, source: &str| json!({"metadata": {"name": name}, "spec": {"source": source}});
        let chart = |name: &str, owner: &str| {
            json!({"metadata": {
                "name": name,
                "annotations": {"objectset.rio.cattle.io/owner-name": owner},
            }})
        };
        let k3s = crate::k3s::MANIFESTS_DIR;
        let addons = list(json!({"items": [
            addon("traefik", &format!("{k3s}/traefik.yaml")),
            addon("metrics-apiservice", &format!("{k3s}/metrics-server/metrics-apiservice.yaml")),
            addon("coredns", &format!("{k3s}/coredns.yaml")),
            addon("local-storage", &format!("{k3s}/local-storage.yaml")),
        ]}));
        let charts = list(json!({"items": [
            chart("traefik-crd", "traefik"),
            chart("gateway-api-crd", "gateway-api-crd"),
        ]}));
        let disable = [Component::Traefik, Component::MetricsServer];
        assert_eq!(
            left_to_remove(Rancher::K3s, &disable, &addons.items, &charts.items, |_| {
                false
            }),
            [
                "addon/traefik",
                "addon/metrics-apiservice",
                "helmchart/traefik-crd"
            ]
        );
        assert_eq!(
            left_to_remove(Rancher::K3s, &[], &addons.items, &charts.items, |_| false),
            Vec::<String>::new()
        );
        assert_eq!(
            left_to_remove(Rancher::K3s, &disable, &[], &charts.items, |_| false),
            ["helmchart/traefik-crd"]
        );

        let rke2 = crate::rke2::MANIFESTS_DIR;
        let addons = list(json!({"items": [
            addon("rke2-traefik", &format!("{rke2}/rke2-traefik.yaml")),
            addon("rke2-traefik-crd", &format!("{rke2}/rke2-traefik-crd.yaml")),
        ]}));
        assert_eq!(
            left_to_remove(
                Rancher::Rke2,
                &[Component::Traefik],
                &addons.items,
                &[],
                |_| { true }
            ),
            Vec::<String>::new()
        );
        let charts = list(json!({"items": [chart("rke2-traefik", "rke2-traefik")]}));
        assert_eq!(
            left_to_remove(
                Rancher::Rke2,
                &[Component::Traefik],
                &addons.items,
                &charts.items,
                |_| true
            ),
            ["helmchart/rke2-traefik"]
        );
    }
}
