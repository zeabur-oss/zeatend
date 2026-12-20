//! What a check of the host or a plan found: one shape for the host checks of `apply` and
//! `doctor` and for the warnings and blockers of a plan. An interface words a [`Finding`] from its
//! code and values.

use serde::Serialize;

use crate::cluster::{Distribution, PortUse, Rancher};
use crate::longhorn::Need;
use crate::size::serialize_us_as_ms;
use crate::tuning::{GoMemory, MemoryPreset, serialize_preset_in_bytes};

/// How a finding weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// Fine.
    Pass,
    /// Worth reading; does not stop `apply`. A warning in `doctor`.
    Warn,
    /// Stops `apply`. Critical in `doctor`.
    Fail,
}

/// What a finding is about, serialized as a camelCase key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Topic {
    /// The process runs as root.
    Root,
    /// systemd is the init system.
    Systemd,
    /// The clock is synchronised.
    Time,
    /// Swap is off.
    Swap,
    /// No memory is kept for a crash kernel.
    CrashKernel,
    /// No files of another Kubernetes distribution.
    OtherKubernetes,
    /// The node's ports are free.
    Ports,
    /// The data directory has room.
    DiskSpace,
    /// Secrets and data are on encrypted disks.
    DiskEncryption,
    /// No Docker, and the FORWARD policy lets Pods out.
    Docker,
    /// The service of K3s, RKE2 or `KubeSolo` runs.
    Service,
    /// The Kubernetes API answers.
    Api,
    /// The install record of zeatend.
    InstallRecord,
    /// The nodes are Ready.
    Nodes,
    /// Each kubelet keeps memory from pods for the OS.
    KubeletReserves,
    /// The API server stores Secrets encrypted.
    SecretsEncryption,
    /// The `GOMEMLIMIT` of `k3s server` leaves its heap room.
    Gomemlimit,
    /// The host's memory against what the distribution needs.
    Memory,
    /// The release of K3s or RKE2.
    Release,
    /// The server a node joins, and how far it is.
    Server,
    /// The ports between the nodes.
    Firewall,
    /// How many servers the control plane has.
    HighAvailability,
    /// Where volumes are kept.
    Storage,
    /// The join token.
    JoinToken,
    /// The release downloads answer, before an install.
    Downloads,
    /// The registry mirrors answer.
    Mirrors,
    /// The node's name in Kubernetes.
    NodeName,
    /// The interface of `network.interface`.
    NetworkInterface,
    /// The host's firewall rules, as `iptables-save` reads them.
    Iptables,
    /// `localhost` on an RKE2 node with only IPv6 node addresses.
    Localhost,
    /// The `search` domains of `/etc/resolv.conf`, which kubelet copies into Pods.
    DnsSearch,
}

/// Files of another Kubernetes distribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Leftover {
    /// The distribution's name, such as `K3s`.
    pub distribution: &'static str,
    /// The file or directory.
    pub path: &'static str,
}

/// A port that is in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusyPort {
    /// The TCP port.
    pub port: u16,
    /// What the node needs it for.
    pub purpose: PortUse,
}

/// The memory a node's kubelet keeps from pods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    /// The node.
    pub name: String,
    /// Its memory less what pods may take, in bytes.
    pub kept_bytes: u64,
}

/// What a check of the host or a plan found. Serialized with the finding's key as `code` and
/// the fields in camelCase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all_fields = "camelCase")]
pub enum Finding {
    /// The process runs as root.
    #[serde(rename = "root.ok")]
    RootOk,
    /// The process does not run as root.
    #[serde(rename = "root.no")]
    RootNo,
    /// systemd is the init system.
    #[serde(rename = "systemd.ok")]
    SystemdOk,
    /// The host does not run systemd.
    #[serde(rename = "systemd.no")]
    SystemdNo,
    /// The clock is synchronised.
    #[serde(rename = "time.ok")]
    TimeOk,
    /// The clock is not synchronised.
    #[serde(rename = "time.drift")]
    TimeDrift,
    /// `timedatectl` did not answer.
    #[serde(rename = "time.unknown")]
    TimeUnknown,
    /// Swap is off.
    #[serde(rename = "swap.off")]
    SwapOff,
    /// Swap is on.
    #[serde(rename = "swap.on")]
    SwapOn,
    /// `/proc/swaps` could not be read.
    #[serde(rename = "swap.unknown")]
    SwapUnknown,
    /// No memory is kept for a crash kernel.
    #[serde(rename = "crash.none")]
    CrashNone,
    /// The kernel keeps memory for a crash kernel.
    #[serde(rename = "crash.kept")]
    CrashKept {
        /// The memory kept, in bytes.
        kept_bytes: u64,
    },
    /// No files of another distribution.
    #[serde(rename = "others.none")]
    OthersNone,
    /// Files of other distributions.
    #[serde(rename = "others.found")]
    OthersFound {
        /// What was found, in the order of the list of known files.
        found: Vec<Leftover>,
    },
    /// Every port the node needs is free.
    #[serde(rename = "ports.free")]
    PortsFree {
        /// The ports.
        ports: Vec<u16>,
    },
    /// Some ports the node needs are in use.
    #[serde(rename = "ports.busy")]
    PortsBusy {
        /// The ports in use.
        ports: Vec<BusyPort>,
    },
    /// The free space could not be read.
    #[serde(rename = "disk.unknown")]
    DiskUnknown {
        /// Where it was read.
        path: String,
    },
    /// Less free space than the cluster needs.
    #[serde(rename = "disk.low")]
    DiskLow {
        /// The free space in bytes.
        free_bytes: u64,
        /// Where it was read.
        path: String,
        /// The least the cluster needs, in bytes.
        needed_bytes: u64,
    },
    /// Enough free space, but little room for growth.
    #[serde(rename = "disk.tight")]
    DiskTight {
        /// The free space in bytes.
        free_bytes: u64,
        /// Where it was read.
        path: String,
        /// The free space that leaves room, in bytes.
        roomy_bytes: u64,
    },
    /// Room to spare.
    #[serde(rename = "disk.ok")]
    DiskOk {
        /// The free space in bytes.
        free_bytes: u64,
        /// Where it was read.
        path: String,
    },
    /// Every path is on a dm-crypt device.
    #[serde(rename = "crypt.yes")]
    CryptYes {
        /// The paths, one per file system.
        paths: Vec<&'static str>,
    },
    /// A path is not encrypted, and encryption is required.
    #[serde(rename = "crypt.requiredPlain")]
    CryptRequiredPlain {
        /// The path.
        path: &'static str,
    },
    /// Whether a path is encrypted could not be told, and encryption is required.
    #[serde(rename = "crypt.requiredUnknown")]
    CryptRequiredUnknown {
        /// The path.
        path: &'static str,
    },
    /// A path is not encrypted.
    #[serde(rename = "crypt.no")]
    CryptNo {
        /// The path.
        path: &'static str,
    },
    /// Whether a path is encrypted could not be told.
    #[serde(rename = "crypt.unknown")]
    CryptUnknown {
        /// The path.
        path: &'static str,
    },
    /// No Docker, and the FORWARD policy is not DROP.
    #[serde(rename = "docker.none")]
    DockerNone,
    /// Docker is on the host.
    #[serde(rename = "docker.found")]
    DockerFound {
        /// Its paths and active units.
        found: Vec<String>,
    },
    /// The iptables FORWARD policy is DROP.
    #[serde(rename = "docker.forwardDrop")]
    ForwardDrop,
    /// The interface of `network.interface` has the addresses the node registers with.
    #[serde(rename = "interface.ok")]
    InterfaceOk {
        /// The interface.
        interface: String,
        /// Its addresses.
        addresses: Vec<String>,
    },
    /// The host has no interface of that name.
    #[serde(rename = "interface.missing")]
    InterfaceMissing {
        /// The interface.
        interface: String,
    },
    /// The interface has no address the node can register with: no IPv4 address and no IPv6
    /// address that is not temporary.
    #[serde(rename = "interface.noAddress")]
    InterfaceNoAddress {
        /// The interface.
        interface: String,
    },
    /// The interface is Tailscale's: it has an address in `100.64.0.0/10`.
    #[serde(rename = "interface.tailscale")]
    InterfaceTailscale {
        /// The interface.
        interface: String,
        /// The address.
        address: String,
    },
    /// `iptables-save` and `ip6tables-save` read the host's rules.
    #[serde(rename = "iptables.ok")]
    IptablesOk,
    /// `iptables-save` or `ip6tables-save` fails, often on nftables rules that iptables-nft
    /// cannot parse. Calico and kube-proxy read the rules with it, so they do not start.
    #[serde(rename = "iptables.unreadable")]
    IptablesUnreadable {
        /// The command.
        command: String,
        /// Its error.
        error: String,
    },
    /// `localhost` resolves to `::1` in `/etc/hosts`.
    #[serde(rename = "localhost.ok")]
    LocalhostOk,
    /// `/etc/hosts` does not map `localhost` to `::1`. On an RKE2 node with only IPv6 node
    /// addresses, etcd, the controller manager, the scheduler and kube-proxy listen on `::1`, and
    /// their probes, which call `localhost`, fail.
    #[serde(rename = "localhost.ipv4")]
    LocalhostIpv4,
    /// The DNS of every search domain answers NXDOMAIN for a made-up name under it.
    #[serde(rename = "dnsSearch.ok")]
    DnsSearchOk {
        /// The search domains.
        domains: Vec<String>,
    },
    /// The DNS of these search domains answers a made-up name under them without NXDOMAIN, as if
    /// it exists. Pods try every name with the search domains first, and a resolver that stops
    /// at that answer, such as musl's, does not find the name itself.
    #[serde(rename = "dnsSearch.exists")]
    DnsSearchExists {
        /// The search domains.
        domains: Vec<String>,
    },
    /// No name server answered for a made-up name under a search domain.
    #[serde(rename = "dnsSearch.unknown")]
    DnsSearchUnknown {
        /// The search domain.
        domain: String,
        /// What failed.
        reason: String,
    },
    /// Both scheduled Pods exchanged traffic and the temporary namespace was deleted.
    #[serde(rename = "worker.verified")]
    WorkerVerified {
        /// Ready worker under test.
        worker: String,
        /// Ready node on the other side of the test.
        peer: String,
    },
    /// A worker check or cleanup failed.
    #[serde(rename = "worker.failed")]
    WorkerFailed {
        /// Requested node.
        worker: String,
        /// The operation that failed and its diagnostic.
        reason: String,
    },
    /// Change since node add, when the worker is the only new node.
    #[serde(rename = "worker.capacity")]
    WorkerCapacity {
        /// Difference in allocatable CPU, in millicores.
        cpu_millis: i64,
        /// Difference in allocatable memory, in bytes.
        memory_bytes: i64,
    },
    /// No comparable inventory on this server.
    #[serde(rename = "worker.capacityUnknown")]
    WorkerCapacityUnknown,
    /// K3s, RKE2 and `KubeSolo` are not installed.
    #[serde(rename = "service.none")]
    NotInstalled,
    /// A download of the release answers.
    #[serde(rename = "downloads.ok")]
    DownloadsOk {
        /// The download.
        url: String,
    },
    /// A download of the release does not answer, so `apply` cannot install it.
    #[serde(rename = "downloads.no")]
    DownloadsNo {
        /// The download.
        url: String,
        /// What failed: the connection, TLS, the proxy or an HTTP status.
        reason: String,
    },
    /// A registry mirror answers.
    #[serde(rename = "mirror.ok")]
    MirrorOk {
        /// The mirror endpoint.
        endpoint: String,
    },
    /// A registry mirror does not answer; containerd tries the next one, then the registry.
    #[serde(rename = "mirror.no")]
    MirrorNo {
        /// The mirror endpoint.
        endpoint: String,
        /// What failed: the connection, TLS or the proxy.
        reason: String,
    },
    /// The K3s installer will replace a nonempty service environment file.
    #[serde(rename = "service.environmentReplaced")]
    ServiceEnvironmentReplaced {
        /// The installer-managed file, never its contents.
        path: String,
    },
    /// The service runs.
    #[serde(rename = "service.running")]
    ServiceRunning {
        /// The systemd unit.
        unit: &'static str,
    },
    /// The service is not enabled at boot.
    #[serde(rename = "service.disabled")]
    ServiceDisabled {
        /// The systemd unit.
        unit: &'static str,
    },
    /// The service does not run.
    #[serde(rename = "service.stopped")]
    ServiceStopped {
        /// The systemd unit.
        unit: &'static str,
    },
    /// The API server answers `/readyz`.
    #[serde(rename = "api.ready")]
    ApiReady,
    /// The API server does not answer `/readyz`.
    #[serde(rename = "api.down")]
    ApiDown {
        /// The systemd unit that runs it.
        unit: &'static str,
    },
    /// zeatend, or the zeabur-installer it takes over from, recorded the install.
    #[serde(rename = "record.ok")]
    RecordOk {
        /// The tool that wrote the record, such as `zeatend 0.1.0`.
        writer: String,
    },
    /// No install record could be read.
    #[serde(rename = "record.missing")]
    RecordMissing {
        /// Where the record is kept.
        path: String,
    },
    /// A newer zeatend wrote the record.
    #[serde(rename = "record.newer")]
    RecordNewer {
        /// The version of the zeatend that wrote it.
        zeatend_version: String,
    },
    /// Every node is Ready.
    #[serde(rename = "nodes.ready")]
    NodesReady {
        /// The nodes.
        names: Vec<String>,
    },
    /// Some nodes are not Ready.
    #[serde(rename = "nodes.notReady")]
    NodesNotReady {
        /// The nodes that are not Ready.
        names: Vec<String>,
        /// The command that shows why.
        command: String,
    },
    /// The cluster has no nodes.
    #[serde(rename = "nodes.none")]
    NodesNone {
        /// The service whose log shows why.
        unit: &'static str,
    },
    /// The nodes could not be read.
    #[serde(rename = "nodes.unknown")]
    NodesUnknown {
        /// Why.
        reason: String,
    },
    /// Every kubelet keeps at least the memory the OS needs from pods.
    #[serde(rename = "reserves.set")]
    ReservesSet {
        /// The nodes.
        names: Vec<String>,
    },
    /// Kubelets that keep less memory from pods than the OS needs: no `system-reserved` or
    /// `kube-reserved`, at most a hard eviction threshold.
    #[serde(rename = "reserves.low")]
    ReservesLow {
        /// The nodes, with what each keeps.
        nodes: Vec<Kept>,
        /// What the OS needs at idle, in bytes.
        needed_bytes: u64,
        /// The cluster's distribution, which says how to set them.
        distribution: Distribution,
    },
    /// The nodes of every etcd member are Ready, and the members are three or more.
    #[serde(rename = "etcd.ready")]
    EtcdReady {
        /// The nodes that run a member.
        members: Vec<String>,
    },
    /// etcd has two members: losing either one stops the control plane.
    #[serde(rename = "etcd.two")]
    EtcdTwo {
        /// The nodes that run a member.
        members: Vec<String>,
    },
    /// The nodes of some etcd members are not Ready.
    #[serde(rename = "etcd.down")]
    EtcdDown {
        /// The nodes that are not Ready.
        down: Vec<String>,
        /// How many members etcd has.
        members: usize,
    },
    /// A node reports no memory that can be read.
    #[serde(rename = "reserves.unknown")]
    ReservesUnknown {
        /// The node.
        name: String,
    },
    /// The `GOMEMLIMIT` of `k3s server` leaves its heap room to double.
    #[serde(rename = "gomemlimit.ok")]
    GomemlimitOk {
        /// What the metrics show.
        memory: GoMemory,
    },
    /// The `GOMEMLIMIT` of `k3s server` holds its heap down, so it collects garbage more often.
    #[serde(rename = "gomemlimit.binding")]
    GomemlimitBinding {
        /// What the metrics show.
        memory: GoMemory,
        /// The smallest preset that fits.
        #[serde(serialize_with = "serialize_preset_in_bytes")]
        suggested: MemoryPreset,
    },
    /// The metrics of `k3s server` cannot be read.
    #[serde(rename = "gomemlimit.unknown")]
    GomemlimitUnknown {
        /// Why.
        reason: String,
    },
    /// The API server writes Secrets encrypted.
    #[serde(rename = "secrets.encrypted")]
    SecretsEncrypted {
        /// The provider it writes them with, such as `aescbc`.
        provider: String,
    },
    /// The API server writes Secrets as they are.
    #[serde(rename = "secrets.plain")]
    SecretsPlain {
        /// The distribution.
        distribution: Rancher,
    },
    /// The host has less memory than the distribution needs.
    #[serde(rename = "memory.low")]
    MemoryLow {
        /// The host's memory, in bytes.
        have_bytes: u64,
        /// What the distribution needs, in bytes.
        min_bytes: u64,
        /// The distribution.
        distribution: Distribution,
    },
    /// A release that this zeatend does not pin: its downloads are checked only against the
    /// release's own checksum list.
    #[serde(rename = "cluster.unsupported")]
    ReleaseUnpinned {
        /// K3s or RKE2.
        distribution: Rancher,
        /// The release tag.
        version: String,
    },
    /// The server's join port did not answer.
    #[serde(rename = "join.server.unreachable")]
    ServerUnreachable {
        /// The URL the node joins through.
        server: String,
        /// The join port.
        port: u16,
    },
    /// The server is farther than one region allows.
    #[serde(rename = "join.rtt.high")]
    ServerFar {
        /// The median round trip, in microseconds; `medianMs` in the JSON, in milliseconds.
        #[serde(rename = "medianMs", serialize_with = "serialize_us_as_ms")]
        median_us: u64,
        /// How many connections were timed.
        samples: usize,
        /// The port they were timed to.
        port: u16,
    },
    /// The server is so far that the cluster will be slow and unstable.
    #[serde(rename = "join.rtt.critical")]
    ServerTooFar {
        /// The median round trip, in microseconds; `medianMs` in the JSON, in milliseconds.
        #[serde(rename = "medianMs", serialize_with = "serialize_us_as_ms")]
        median_us: u64,
        /// How many connections were timed.
        samples: usize,
        /// The port they were timed to.
        port: u16,
    },
    /// Every node belongs at one provider in one region.
    #[serde(rename = "join.sameRegion")]
    SameRegion,
    /// Ports on the server besides the join port that did not answer.
    #[serde(rename = "join.port.closed")]
    ServerPortsClosed {
        /// The TCP ports.
        ports: Vec<u16>,
        /// The server's host.
        host: String,
    },
    /// The ports to allow between the nodes.
    #[serde(rename = "join.ports")]
    JoinPorts {
        /// K3s or RKE2.
        distribution: Rancher,
    },
    /// The UDP port between the nodes cannot be checked.
    #[serde(rename = "join.udp")]
    UdpUnchecked {
        /// The UDP port.
        port: u16,
    },
    /// A control plane survives losing a server only with three or more.
    #[serde(rename = "join.servers.ha")]
    ServersHa,
    /// Volumes on local-path storage stay on their node.
    #[serde(rename = "join.storage.local")]
    LocalStorage,
    /// The token has no CA hash, so the node trusts any server at the address.
    #[serde(rename = "join.token.unpinned")]
    TokenUnpinned,
    /// The node has what Longhorn needs.
    #[serde(rename = "longhorn.ready")]
    LonghornReady,
    /// The node lacks what Longhorn needs.
    #[serde(rename = "longhorn.missing")]
    LonghornMissing {
        /// What it lacks.
        needs: Vec<Need>,
    },
    /// The node name is `localhost`, which does not tell which machine a finding is about.
    #[serde(rename = "nodeName.localhost")]
    NodeNameLocalhost,
}

/// How many etcd members must run for etcd to take writes: a majority of `members`.
#[must_use]
pub const fn etcd_quorum(members: usize) -> usize {
    members / 2 + 1
}

impl Finding {
    /// What it is about.
    #[must_use]
    pub const fn topic(&self) -> Topic {
        match self {
            Self::RootOk | Self::RootNo => Topic::Root,
            Self::SystemdOk | Self::SystemdNo => Topic::Systemd,
            Self::TimeOk | Self::TimeDrift | Self::TimeUnknown => Topic::Time,
            Self::SwapOff | Self::SwapOn | Self::SwapUnknown => Topic::Swap,
            Self::CrashNone | Self::CrashKept { .. } => Topic::CrashKernel,
            Self::OthersNone | Self::OthersFound { .. } => Topic::OtherKubernetes,
            Self::PortsFree { .. } | Self::PortsBusy { .. } => Topic::Ports,
            Self::DiskUnknown { .. }
            | Self::DiskLow { .. }
            | Self::DiskTight { .. }
            | Self::DiskOk { .. } => Topic::DiskSpace,
            Self::CryptYes { .. }
            | Self::CryptRequiredPlain { .. }
            | Self::CryptRequiredUnknown { .. }
            | Self::CryptNo { .. }
            | Self::CryptUnknown { .. } => Topic::DiskEncryption,
            Self::DockerNone | Self::DockerFound { .. } | Self::ForwardDrop => Topic::Docker,
            Self::NotInstalled
            | Self::ServiceEnvironmentReplaced { .. }
            | Self::ServiceDisabled { .. }
            | Self::ServiceRunning { .. }
            | Self::ServiceStopped { .. } => Topic::Service,
            Self::ApiReady | Self::ApiDown { .. } => Topic::Api,
            Self::RecordOk { .. } | Self::RecordMissing { .. } | Self::RecordNewer { .. } => {
                Topic::InstallRecord
            }
            Self::WorkerVerified { .. }
            | Self::WorkerFailed { .. }
            | Self::WorkerCapacity { .. }
            | Self::WorkerCapacityUnknown
            | Self::NodesReady { .. }
            | Self::NodesNotReady { .. }
            | Self::NodesNone { .. }
            | Self::NodesUnknown { .. } => Topic::Nodes,
            Self::ReservesSet { .. } | Self::ReservesLow { .. } | Self::ReservesUnknown { .. } => {
                Topic::KubeletReserves
            }
            Self::SecretsEncrypted { .. } | Self::SecretsPlain { .. } => Topic::SecretsEncryption,
            Self::GomemlimitOk { .. }
            | Self::GomemlimitBinding { .. }
            | Self::GomemlimitUnknown { .. } => Topic::Gomemlimit,
            Self::MemoryLow { .. } => Topic::Memory,
            Self::ReleaseUnpinned { .. } => Topic::Release,
            Self::ServerUnreachable { .. }
            | Self::ServerFar { .. }
            | Self::ServerTooFar { .. }
            | Self::SameRegion => Topic::Server,
            Self::ServerPortsClosed { .. } | Self::JoinPorts { .. } | Self::UdpUnchecked { .. } => {
                Topic::Firewall
            }
            Self::ServersHa
            | Self::EtcdReady { .. }
            | Self::EtcdTwo { .. }
            | Self::EtcdDown { .. } => Topic::HighAvailability,
            Self::LocalStorage | Self::LonghornReady | Self::LonghornMissing { .. } => {
                Topic::Storage
            }
            Self::TokenUnpinned => Topic::JoinToken,
            Self::DownloadsOk { .. } | Self::DownloadsNo { .. } => Topic::Downloads,
            Self::MirrorOk { .. } | Self::MirrorNo { .. } => Topic::Mirrors,
            Self::NodeNameLocalhost => Topic::NodeName,
            Self::InterfaceOk { .. }
            | Self::InterfaceMissing { .. }
            | Self::InterfaceNoAddress { .. }
            | Self::InterfaceTailscale { .. } => Topic::NetworkInterface,
            Self::IptablesOk | Self::IptablesUnreadable { .. } => Topic::Iptables,
            Self::LocalhostOk | Self::LocalhostIpv4 => Topic::Localhost,
            Self::DnsSearchOk { .. }
            | Self::DnsSearchExists { .. }
            | Self::DnsSearchUnknown { .. } => Topic::DnsSearch,
        }
    }

    /// Whether it passes, warns or stops `apply`.
    #[must_use]
    pub const fn status(&self) -> Status {
        match self {
            Self::RootOk
            | Self::SystemdOk
            | Self::TimeOk
            | Self::SwapOff
            | Self::CrashNone
            | Self::OthersNone
            | Self::PortsFree { .. }
            | Self::DiskOk { .. }
            | Self::CryptYes { .. }
            | Self::DockerNone
            | Self::ServiceRunning { .. }
            | Self::ApiReady
            | Self::RecordOk { .. }
            | Self::WorkerVerified { .. }
            | Self::WorkerCapacity { .. }
            | Self::NodesReady { .. }
            | Self::ReservesSet { .. }
            | Self::EtcdReady { .. }
            | Self::SecretsEncrypted { .. }
            | Self::GomemlimitOk { .. }
            | Self::LonghornReady
            | Self::DownloadsOk { .. }
            | Self::MirrorOk { .. }
            | Self::InterfaceOk { .. }
            | Self::IptablesOk
            | Self::LocalhostOk
            | Self::DnsSearchOk { .. } => Status::Pass,
            Self::ServiceEnvironmentReplaced { .. }
            | Self::ServiceDisabled { .. }
            | Self::TimeDrift
            | Self::TimeUnknown
            | Self::SwapOn
            | Self::SwapUnknown
            | Self::CrashKept { .. }
            | Self::OthersFound { .. }
            | Self::DiskUnknown { .. }
            | Self::DiskTight { .. }
            | Self::CryptNo { .. }
            | Self::CryptUnknown { .. }
            | Self::RecordMissing { .. }
            | Self::RecordNewer { .. }
            | Self::ReservesLow { .. }
            | Self::ReservesUnknown { .. }
            | Self::EtcdTwo { .. }
            | Self::EtcdDown { .. }
            | Self::GomemlimitBinding { .. }
            | Self::GomemlimitUnknown { .. }
            | Self::MemoryLow { .. }
            | Self::ReleaseUnpinned { .. }
            | Self::ServerFar { .. }
            | Self::ServerTooFar { .. }
            | Self::SameRegion
            | Self::ServerPortsClosed { .. }
            | Self::JoinPorts { .. }
            | Self::UdpUnchecked { .. }
            | Self::ServersHa
            | Self::LocalStorage
            | Self::TokenUnpinned
            | Self::MirrorNo { .. }
            | Self::NodeNameLocalhost
            | Self::DnsSearchExists { .. }
            | Self::DnsSearchUnknown { .. }
            | Self::WorkerCapacityUnknown => Status::Warn,
            Self::RootNo
            | Self::SystemdNo
            | Self::PortsBusy { .. }
            | Self::DiskLow { .. }
            | Self::CryptRequiredPlain { .. }
            | Self::CryptRequiredUnknown { .. }
            | Self::DockerFound { .. }
            | Self::ForwardDrop
            | Self::NotInstalled
            | Self::DownloadsNo { .. }
            | Self::ServiceStopped { .. }
            | Self::ApiDown { .. }
            | Self::WorkerFailed { .. }
            | Self::NodesNotReady { .. }
            | Self::NodesNone { .. }
            | Self::NodesUnknown { .. }
            | Self::SecretsPlain { .. }
            | Self::ServerUnreachable { .. }
            | Self::LonghornMissing { .. }
            | Self::InterfaceMissing { .. }
            | Self::InterfaceNoAddress { .. }
            | Self::InterfaceTailscale { .. }
            | Self::IptablesUnreadable { .. }
            | Self::LocalhostIpv4 => Status::Fail,
        }
    }
}

/// A finding with what it is about and how it weighs, as the JSON forms show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// What was checked.
    pub name: Topic,
    /// The outcome.
    pub status: Status,
    /// What was found.
    #[serde(flatten)]
    pub finding: Finding,
}

impl From<Finding> for Check {
    fn from(finding: Finding) -> Self {
        Self {
            name: finding.topic(),
            status: finding.status(),
            finding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_serializes_its_finding_with_a_code_and_named_fields() {
        let check = |finding| serde_json::to_value(Check::from(finding)).unwrap();
        assert_eq!(
            check(Finding::DiskLow {
                free_bytes: 3_250_586 * 1024,
                path: "/var/lib".to_owned(),
                needed_bytes: 10 << 30,
            }),
            serde_json::json!({
                "name": "diskSpace",
                "status": "fail",
                "code": "disk.low",
                "freeBytes": 3_328_600_064_u64,
                "path": "/var/lib",
                "neededBytes": 10_737_418_240_u64,
            })
        );
        assert_eq!(
            check(Finding::MemoryLow {
                have_bytes: 1024 << 20,
                min_bytes: 1900 << 20,
                distribution: Distribution::K3s,
            }),
            serde_json::json!({
                "name": "memory",
                "status": "warn",
                "code": "memory.low",
                "haveBytes": 1024 << 20,
                "minBytes": 1900 << 20,
                "distribution": "k3s",
            })
        );
        assert_eq!(
            check(Finding::RootOk),
            serde_json::json!({"name": "root", "status": "pass", "code": "root.ok"})
        );
        assert_eq!(
            check(Finding::PortsBusy {
                ports: vec![BusyPort {
                    port: 6443,
                    purpose: PortUse::KubernetesApi
                }],
            }),
            serde_json::json!({
                "name": "ports",
                "status": "fail",
                "code": "ports.busy",
                "ports": [{"port": 6443, "purpose": "kubernetesApi"}],
            })
        );
        assert_eq!(
            check(Finding::OthersFound {
                found: vec![Leftover {
                    distribution: "K3s",
                    path: "/etc/rancher/k3s"
                }],
            }),
            serde_json::json!({
                "name": "otherKubernetes",
                "status": "warn",
                "code": "others.found",
                "found": [{"distribution": "K3s", "path": "/etc/rancher/k3s"}],
            })
        );
        let suggested = serde_json::to_value(Finding::GomemlimitBinding {
            memory: GoMemory {
                live_bytes: 1 << 30,
                goal_bytes: 1 << 30,
                limit_bytes: 1 << 30,
                other_bytes: 0,
                limiter_cycle: 0,
            },
            suggested: MemoryPreset::Custom {
                kube_reserved_mib: 4051,
                gomemlimit_mib: 2954,
            },
        })
        .unwrap();
        assert_eq!(suggested["memory"]["liveBytes"], 1 << 30);
        assert_eq!(
            suggested["suggested"],
            serde_json::json!({
                "preset": "custom",
                "kubeReservedBytes": 4051_u64 << 20,
                "gomemlimitBytes": 2954_u64 << 20,
            })
        );
        assert_eq!(
            check(Finding::CryptRequiredPlain { path: "/" }),
            serde_json::json!({
                "name": "diskEncryption",
                "status": "fail",
                "code": "crypt.requiredPlain",
                "path": "/",
            })
        );
    }
}
