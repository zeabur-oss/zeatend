//! zeatend's configuration file.
//!
//! One file holds every choice, so the same install can be planned again, kept in version control
//! and used as a test input. Secret values never appear here: a join token is in a file of mode
//! 0600 that the configuration names, or in the configuration file, which must then be mode 0600.

use std::collections::BTreeMap;

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use crate::PlanError;
use crate::authentication::ApiServer;
use crate::cluster::Distribution;
use crate::longhorn::Storage;
use crate::registry::{self, Proxy, RegistryHost};
use crate::telemetry::Switch;
use crate::token::JoinToken;
use crate::tuning::MemoryPreset;

/// The configuration of the first node of a cluster.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    /// `k3s`, the default; `rke2` for a control plane of three servers on larger hosts;
    /// `kubesolo` for one node with little memory.
    #[serde(default)]
    pub distribution: Distribution,
    /// A K3s or RKE2 release other than the pinned one, such as `v1.37.1+k3s1` or
    /// `v1.37.1+rke2r1`. Its downloads are checked only against the release's own checksum list,
    /// so the plan warns that it is unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Packaged components that K3s or RKE2 does not deploy. Absent: each deploys its own
    /// defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disable: Vec<Component>,
    /// The API server's settings.
    #[serde(default, skip_serializing_if = "ApiServer::is_empty")]
    pub api_server: ApiServer,
    /// What the host prepares for storage that the Zeabur catalog installs.
    #[serde(default, skip_serializing_if = "Storage::is_empty")]
    pub storage: Storage,
    /// For each registry, such as `docker.io`, or `*` for any registry without its own, the
    /// mirrors to try in turn. The registry itself is always tried last.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub registry_mirrors: BTreeMap<String, Vec<String>>,
    /// Credentials and CAs of registry and mirror hosts, by `<host>[:<port>]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub registry_hosts: BTreeMap<String, RegistryHost>,
    /// The proxy for zeatend's downloads and the node's service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// The network the node uses. K3s and RKE2 only.
    #[serde(default, skip_serializing_if = "Network::is_empty")]
    pub network: Network,
    /// Host settings.
    #[serde(default)]
    pub host: Host,
    /// K3s only: keep the cluster's data in embedded etcd instead of `SQLite`, so that more
    /// servers can join. On an installed server, the next `apply` restarts K3s, which moves the
    /// data to etcd. RKE2 always runs etcd.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cluster_init: bool,
    /// The memory preset of a K3s server. Absent: the host's size picks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryPreset>,
    /// `on`, `off` or `debug`, as `ZEATEND_TELEMETRY` takes them; `false` and `true` mean `off`
    /// and `on` (docs/reference/telemetry.mdx).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<Switch>,
}

/// The network a node uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Network {
    /// The interface, such as `eth1` on a private network. The node registers with its
    /// addresses and the pod network runs over it; the default-route addresses become the
    /// node's external addresses. Absent: the interfaces with default routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
}

impl Network {
    /// Nothing is set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.interface.is_none()
    }

    /// The interface is a name Linux takes: 1 to 15 bytes, none of them `/`, `:`, white space or
    /// a control character, and not `.` or `..`. `KubeSolo` takes none.
    fn check(&self, distribution: Distribution) -> Result<(), PlanError> {
        let Some(name) = self.interface.as_deref() else {
            return Ok(());
        };
        if distribution == Distribution::KubeSolo {
            return Err(PlanError::Config(
                "network.interface: KubeSolo runs one node and has no network between nodes; \
                 remove it"
                    .to_owned(),
            ));
        }
        let valid = (1..=15).contains(&name.len())
            && name != "."
            && name != ".."
            && !name
                .bytes()
                .any(|b| b == b'/' || b == b':' || b.is_ascii_whitespace() || b.is_ascii_control());
        if valid {
            Ok(())
        } else {
            Err(PlanError::Config(format!(
                "network.interface: `{name}` is not an interface name such as eth1"
            )))
        }
    }
}

/// A packaged component of K3s or RKE2 that the configuration can turn off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Component {
    /// The packaged ingress controller, Traefik on K3s and on RKE2 v1.36 and later.
    Traefik,
    /// metrics-server.
    MetricsServer,
    /// K3s's local-path provisioner and its default storage class. RKE2 has none.
    LocalStorage,
}

impl Component {
    /// Every component, in the order the configuration lists them.
    pub const ALL: [Self; 3] = [Self::Traefik, Self::MetricsServer, Self::LocalStorage];

    /// The name in the configuration.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Traefik => "traefik",
            Self::MetricsServer => "metrics-server",
            Self::LocalStorage => "local-storage",
        }
    }
}

/// Each component in `disable` must be one that `distribution` packages.
fn check_disable(distribution: Distribution, disable: &[Component]) -> Result<(), PlanError> {
    disable
        .iter()
        .find(|c| distribution.packaged(**c).is_none())
        .map_or(Ok(()), |component| {
            Err(PlanError::Config(format!(
                "disable: {} packages no {}; remove it",
                distribution.title(),
                component.name()
            )))
        })
}

/// Host settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Host {
    /// Extra names and addresses for the API server certificate.
    #[serde(default)]
    pub tls_san: Vec<String>,
    /// Stop when the root or data directory is not on an encrypted device.
    #[serde(default)]
    pub require_encrypted_disk: bool,
    /// The node's name in Kubernetes. Absent: the host name in lower case, unless it is made
    /// from the host's address, then `node-<6 hex>`. Once installed, a node keeps its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_name: Option<String>,
}

impl Host {
    fn check(&self) -> Result<(), PlanError> {
        self.node_name
            .as_deref()
            .map_or(Ok(()), crate::node_name::check)
    }
}

/// A configuration file: a new cluster, or a node joining one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Document {
    /// The first node: `KubeSolo`, K3s or RKE2.
    Install(Config),
    /// Another node: K3s or RKE2, joined to an existing cluster.
    Join(JoinConfig),
}

impl Document {
    /// The `telemetry` key.
    #[must_use]
    pub const fn telemetry(&self) -> Option<Switch> {
        match self {
            Self::Install(config) => config.telemetry,
            Self::Join(config) => config.telemetry,
        }
    }

    /// Parses a configuration file of either kind: a top-level `join` key makes it a join.
    ///
    /// # Errors
    ///
    /// When the YAML is empty, does not match or holds an invalid value. An empty file is
    /// refused rather than read as the defaults: a pipe from a failed `node add` leaves one,
    /// and the defaults install a new cluster instead of joining.
    pub fn parse(yaml: &str) -> Result<Self, PlanError> {
        /// The key that tells the kinds apart.
        #[derive(Deserialize)]
        struct Kind {
            join: Option<IgnoredAny>,
        }
        let kind: Option<Kind> = from_yaml(yaml).map_err(|e| PlanError::Config(e.to_string()))?;
        let kind = kind.ok_or_else(|| {
            PlanError::Config("the configuration is empty; write `{}` for the defaults".to_owned())
        })?;
        if kind.join.is_some() {
            JoinConfig::parse(yaml).map(Self::Join)
        } else {
            Config::parse(yaml).map(Self::Install)
        }
    }
}

/// Reads `yaml`. An error names the line, the column and the cause without an excerpt of the
/// file, because a configuration and a kubeconfig hold secrets and an error goes to the journal.
///
/// # Errors
///
/// When the YAML does not match `T`.
pub fn from_yaml<T: serde::de::DeserializeOwned>(yaml: &str) -> Result<T, serde_saphyr::Error> {
    serde_saphyr::from_str_with_options(yaml, serde_saphyr::options! { with_snippet: false })
}

/// A node joining an existing cluster.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinConfig {
    /// The cluster to join.
    pub join: Join,
    /// The cluster's distribution, K3s or RKE2.
    #[serde(default)]
    pub distribution: Distribution,
    /// A K3s or RKE2 release other than the pinned one; it must match the cluster's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Servers only: the packaged components the cluster does not deploy. Give each server the
    /// same list, as each one deploys the packaged components.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disable: Vec<Component>,
    /// Servers only: the API server's settings. Give each server the same, as each one runs an
    /// API server.
    #[serde(default, skip_serializing_if = "ApiServer::is_empty")]
    pub api_server: ApiServer,
    /// What the host prepares for storage. Give each node the same as the first one.
    #[serde(default, skip_serializing_if = "Storage::is_empty")]
    pub storage: Storage,
    /// For each registry, such as `docker.io`, or `*` for any registry without its own, the
    /// mirrors to try in turn. The registry itself is always tried last.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub registry_mirrors: BTreeMap<String, Vec<String>>,
    /// Credentials and CAs of registry and mirror hosts, by `<host>[:<port>]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub registry_hosts: BTreeMap<String, RegistryHost>,
    /// The proxy for zeatend's downloads and the node's service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// The network the node uses.
    #[serde(default, skip_serializing_if = "Network::is_empty")]
    pub network: Network,
    /// Host settings. `tlsSan` applies to servers only.
    #[serde(default)]
    pub host: Host,
    /// `on`, `off` or `debug`, as `ZEATEND_TELEMETRY` takes them; `false` and `true` mean `off`
    /// and `on` (docs/reference/telemetry.mdx).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<Switch>,
}

/// The `join` section. `Debug` leaves the token out.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Join {
    /// The server to join through: `https://<address>:6443` on K3s, `https://<address>:9345`
    /// (RKE2's supervisor) on RKE2.
    pub server: String,
    /// `worker` (default) or `server`.
    #[serde(default)]
    pub role: Role,
    /// The join token, `K10<ca-hash>::<credentials>`. The configuration file must then be mode
    /// 0600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// A file (mode 0600) holding the join token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_file: Option<String>,
    /// The names of the cluster's nodes; this node takes another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub node_names: Vec<String>,
    /// Cluster facts collected by `node add`, before the new host has API credentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<JoinCluster>,
}

/// The server's view at token creation. Node UIDs distinguish clusters with identical names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinCluster {
    /// The distribution running on the server.
    pub distribution: Distribution,
    /// The running release.
    pub version: String,
    /// A server can join K3s only with embedded etcd.
    pub etcd: bool,
    /// Compare these with the nodes visible to an installed kubelet.
    pub node_uids: Vec<String>,
}

impl std::fmt::Debug for Join {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Join")
            .field("server", &self.server)
            .field("role", &self.role)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("token_file", &self.token_file)
            .field("node_names", &self.node_names)
            .field("cluster", &self.cluster)
            .finish()
    }
}

/// What a joining node runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// An agent: runs workloads.
    #[default]
    Worker,
    /// A server: control plane and etcd, and workloads. On K3s, the first server must run etcd
    /// (`clusterInit`).
    Server,
}

impl Role {
    /// `worker` or `server`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Server => "server",
        }
    }
}

impl JoinConfig {
    /// Its registry and proxy settings, with the passwords read for them.
    #[must_use]
    pub const fn registry<'a>(
        &'a self,
        passwords: &'a BTreeMap<String, registry::Password>,
    ) -> registry::Settings<'a> {
        registry::Settings {
            mirrors: &self.registry_mirrors,
            hosts: &self.registry_hosts,
            proxy: self.proxy.as_ref(),
            passwords,
        }
    }

    /// Parses and checks a join configuration.
    ///
    /// # Errors
    ///
    /// When the YAML does not match or a value is invalid.
    pub fn parse(yaml: &str) -> Result<Self, PlanError> {
        let config: Self = from_yaml(yaml).map_err(|e| PlanError::Config(e.to_string()))?;
        config.check()?;
        Ok(config)
    }

    /// K3s or RKE2.
    ///
    /// # Errors
    ///
    /// When the distribution is `KubeSolo`, which takes no other node.
    pub fn rancher(&self) -> Result<crate::cluster::Rancher, PlanError> {
        self.distribution.rancher().ok_or_else(|| {
            PlanError::Config(
                "distribution: kubesolo runs one node; a node joins K3s or RKE2 only".to_owned(),
            )
        })
    }

    /// Checks the values serde cannot.
    ///
    /// # Errors
    ///
    /// The first invalid value.
    pub fn check(&self) -> Result<(), PlanError> {
        let join = &self.join;
        let rancher = self.rancher()?;
        check_version(self.distribution, self.version.as_deref())?;
        server_address(&join.server, rancher.join_port())?;
        match (&join.token, &join.token_file) {
            (Some(_), Some(_)) => {
                return Err(PlanError::Config(
                    "join: set token or tokenFile, not both".to_owned(),
                ));
            }
            (None, None) => return Err(PlanError::NoJoinToken),
            (Some(token), None) => {
                check_token(token, join.role)?;
            }
            (None, Some(_)) => {}
        }
        if join.role == Role::Worker && !self.host.tls_san.is_empty() {
            return Err(PlanError::Config(
                "host.tlsSan applies to servers; a worker serves no Kubernetes API".to_owned(),
            ));
        }
        if join.role == Role::Worker && !self.disable.is_empty() {
            return Err(PlanError::Config(
                "disable applies to servers; a worker deploys no packaged components".to_owned(),
            ));
        }
        if join.role == Role::Worker && !self.api_server.is_empty() {
            return Err(PlanError::Config(
                "apiServer applies to servers; a worker serves no Kubernetes API".to_owned(),
            ));
        }
        check_disable(self.distribution, &self.disable)?;
        self.api_server.check()?;
        self.network.check(self.distribution)?;
        registry::check(
            &self.registry_mirrors,
            &self.registry_hosts,
            self.proxy.as_ref(),
        )?;
        self.host.check()
    }
}

/// The host and port of a join URL, `https://<host>:<port>` with nothing after it; without a
/// port, `default_port`.
///
/// # Errors
///
/// When the URL is not of that form.
pub fn server_address(url: &str, default_port: u16) -> Result<(String, u16), PlanError> {
    let bad = || {
        PlanError::Config(format!(
            "join.server `{url}` is not of the form https://<address>:{default_port}"
        ))
    };
    let rest = url.strip_prefix("https://").ok_or_else(bad)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('/') || rest.contains('@') || rest.is_empty() {
        return Err(bad());
    }
    let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
        let (host, after) = v6.split_once(']').ok_or_else(bad)?;
        (host, after.strip_prefix(':'))
    } else {
        match rest.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            Some(_) => return Err(bad()),
            None => (rest, None),
        }
    };
    let port = match port {
        Some(p) => p.parse::<u16>().ok().ok_or_else(bad)?,
        None => default_port,
    };
    if host.is_empty() {
        return Err(bad());
    }
    Ok((host.to_owned(), port))
}

/// A release override is a release tag of the distribution, `v1.37.1+k3s1` or `v1.37.1+rke2r1`.
/// `KubeSolo` takes none.
/// Validate a release from the API before writing it to a join file.
///
/// # Errors
///
/// Returns an error when the tag does not belong to this distribution.
pub fn check_version(distribution: Distribution, version: Option<&str>) -> Result<(), PlanError> {
    let Some(version) = version else {
        return Ok(());
    };
    let build = match distribution {
        Distribution::KubeSolo => {
            return Err(PlanError::Config(
                "distribution: kubesolo installs the pinned KubeSolo release; remove version"
                    .to_owned(),
            ));
        }
        Distribution::K3s => "k3s",
        Distribution::Rke2 => "rke2r",
    };
    if is_release_tag(version, build) {
        Ok(())
    } else {
        Err(PlanError::Config(format!(
            "version: {version} is not a {} release tag such as v1.37.1+{build}1",
            distribution.title()
        )))
    }
}

/// Whether `version` is `v<major>.<minor>.<patch>+<build><n>`, such as `v1.37.1+k3s1`.
fn is_release_tag(version: &str, build: &str) -> bool {
    let Some((release, metadata)) = version.strip_prefix('v').and_then(|v| v.split_once('+'))
    else {
        return false;
    };
    let numbers: Vec<&str> = release.split('.').collect();
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    numbers.len() == 3
        && numbers.iter().all(|n| number(n))
        && metadata.strip_prefix(build).is_some_and(number)
}

/// A join token, which a server must not take as a bootstrap token.
///
/// # Errors
///
/// When it is malformed, or a bootstrap token is given to a server.
pub fn check_token(token: &str, role: Role) -> Result<(), PlanError> {
    let token = JoinToken::parse(token)?;
    if role == Role::Server && token.bootstrap_id().is_some() {
        return Err(PlanError::BootstrapTokenForServer);
    }
    Ok(())
}

impl Config {
    /// Its registry and proxy settings, with the passwords read for them.
    #[must_use]
    pub const fn registry<'a>(
        &'a self,
        passwords: &'a BTreeMap<String, registry::Password>,
    ) -> registry::Settings<'a> {
        registry::Settings {
            mirrors: &self.registry_mirrors,
            hosts: &self.registry_hosts,
            proxy: self.proxy.as_ref(),
            passwords,
        }
    }

    /// Parses and checks a configuration file.
    ///
    /// # Errors
    ///
    /// When the YAML does not match or a value is invalid.
    pub fn parse(yaml: &str) -> Result<Self, PlanError> {
        let config: Self = from_yaml(yaml).map_err(|e| PlanError::Config(e.to_string()))?;
        config.check()?;
        Ok(config)
    }

    /// Checks the values serde cannot.
    ///
    /// # Errors
    ///
    /// The first invalid value.
    pub fn check(&self) -> Result<(), PlanError> {
        check_version(self.distribution, self.version.as_deref())?;
        check_disable(self.distribution, &self.disable)?;
        if self.distribution == Distribution::KubeSolo && self.storage.longhorn {
            return Err(PlanError::Config(
                "storage.longhorn: KubeSolo runs one node, and Longhorn keeps copies of a volume \
                 on other nodes; remove it"
                    .to_owned(),
            ));
        }
        if self.cluster_init && self.distribution != Distribution::K3s {
            return Err(PlanError::Config(format!(
                "clusterInit: only K3s takes it; remove it for {}",
                self.distribution.title()
            )));
        }
        if self.memory.is_some() && self.distribution != Distribution::K3s {
            return Err(PlanError::Config(format!(
                "memory: only K3s takes a memory preset; remove it for {}",
                self.distribution.title()
            )));
        }
        self.api_server.check()?;
        self.network.check(self.distribution)?;
        registry::check(
            &self.registry_mirrors,
            &self.registry_hosts,
            self.proxy.as_ref(),
        )?;
        self.host.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parse_error_names_the_position_without_the_secrets() {
        let token = format!("K10{}::abcdef.0123456789abcdef", "a".repeat(64));
        let join = "join:\n  server: https://10.0.0.5:6443\n";
        let mirror = "registryHosts:\n  r.example.com:\n    username: ci\n    password:";
        for (yaml, secret, line) in [
            (
                format!("{join}  token: {token} role: worker\n"),
                "0123456789abcdef",
                3,
            ),
            (
                format!("{join}  token: s3cret-pw\n  rol: server\n"),
                "s3cret-pw",
                4,
            ),
            (format!("{mirror} s3cret-pw\n"), "s3cret-pw", 4),
            (
                "proxy:\n  https: http://ci:s3cret-pw@proxy:3128\n  noproxy: []\n".to_owned(),
                "s3cret-pw",
                3,
            ),
            (format!("{mirror} \"s3cret-pw\n"), "s3cret-pw", 4),
            (format!("{mirror} [s3cret-pw]\n"), "s3cret-pw", 4),
        ] {
            let error = Document::parse(&yaml).unwrap_err().to_string();
            assert!(!error.contains(secret), "{error}");
            assert!(error.contains(&format!("line {line},")), "{error}");
        }
    }

    #[test]
    fn an_empty_file_installs_k3s() {
        let c = Config::parse("{}\n").unwrap();
        assert_eq!(c, Config::default());
        assert_eq!(c.distribution, Distribution::K3s);
        let solo = Config::parse("distribution: kubesolo\n").unwrap();
        assert_eq!(solo.distribution, Distribution::KubeSolo);
        assert!(Config::parse("typo: 1\n").is_err());
        assert!(Config::parse("use: personal\n").is_err());
    }

    #[test]
    fn network_interface_names_an_interface_of_k3s_or_rke2() {
        for distribution in ["k3s", "rke2"] {
            let c = Config::parse(&format!(
                "distribution: {distribution}\nnetwork:\n  interface: eth1\n"
            ))
            .unwrap();
            assert_eq!(c.network.interface.as_deref(), Some("eth1"));
        }
        let solo = Config::parse("distribution: kubesolo\nnetwork: {interface: eth1}\n")
            .unwrap_err()
            .to_string();
        assert!(solo.contains("KubeSolo runs one node"), "{solo}");
        for bad in [
            "\"\"",
            "../etc",
            "eth0:1",
            "a-name-of-16-bytes",
            "\"..\"",
            "\"e th\"",
        ] {
            let error = Config::parse(&format!("network: {{interface: {bad}}}\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains("is not an interface name"), "{bad}: {error}");
        }
        assert!(Config::parse("network: {iface: eth1}\n").is_err());
        let join = JoinConfig::parse(
            "join:\n  server: https://10.0.0.5:6443\n  tokenFile: /t\nnetwork: {interface: \"a/b\"}\n",
        )
        .unwrap_err()
        .to_string();
        assert!(join.contains("network.interface"), "{join}");
    }

    #[test]
    fn memory_takes_a_preset_and_custom_takes_both_values() {
        assert_eq!(Config::parse("{}\n").unwrap().memory, None);
        assert_eq!(
            Config::parse("memory: {preset: large}\n").unwrap().memory,
            Some(MemoryPreset::Large)
        );
        assert_eq!(
            Config::parse("memory: {preset: custom, kubeReservedMib: 3072, gomemlimitMib: 2560}\n")
                .unwrap()
                .memory,
            Some(MemoryPreset::Custom {
                kube_reserved_mib: 3072,
                gomemlimit_mib: 2560
            })
        );
        for refused in [
            "memory: {preset: huge}\n",
            "memory: {preset: custom, kubeReservedMib: 3072}\n",
            "memory: {preset: large, gomemlimitMib: 2560}\n",
            "memory: {preset: custom, kubeReservedMib: 2048, gomemlimitMib: 2560}\n",
            "distribution: rke2\nmemory: {preset: large}\n",
            "distribution: kubesolo\nmemory: {preset: small}\n",
        ] {
            assert!(Config::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn storage_longhorn_prepares_k3s_and_rke2_nodes_but_not_kubesolo() {
        assert!(
            Config::parse("storage: {longhorn: true}\n")
                .unwrap()
                .storage
                .longhorn
        );
        assert!(!Config::parse("{}\n").unwrap().storage.longhorn);
        let Document::Join(joined) = join("storage: {longhorn: true}\n").unwrap() else {
            panic!("not a join");
        };
        assert!(joined.storage.longhorn);
        assert!(Config::parse("storage: {longhorn: yes-please}\n").is_err());
        assert!(Config::parse("storage: {ceph: true}\n").is_err());
        let error = Config::parse("distribution: kubesolo\nstorage: {longhorn: true}\n")
            .unwrap_err()
            .to_string();
        assert!(error.contains("KubeSolo runs one node"), "{error}");
    }

    #[test]
    fn a_node_name_must_be_a_kubernetes_name() {
        let named = Config::parse("host: {nodeName: db-1}\n").unwrap();
        assert_eq!(named.host.node_name.as_deref(), Some("db-1"));
        assert!(Config::parse("host: {nodeName: DB_1}\n").is_err());
        assert!(Config::parse("distribution: kubesolo\nhost: {nodeName: -solo}\n").is_err());
        assert!(join("host: {nodeName: Worker.1}\n").is_err());
        assert!(join("host: {nodeName: worker-1}\n").is_ok());
    }

    const HASH: &str = "2c2a4a3f5e0e5e7f3c1b1d9a8f7e6d5c4b3a29181716151413121110090807aa";

    fn join(extra: &str) -> Result<Document, PlanError> {
        Document::parse(&format!(
            "distribution: rke2\njoin:\n  server: https://10.0.0.5:9345\n  token: K10{HASH}::abcdef.0123456789abcdef\n{extra}"
        ))
    }

    #[test]
    fn a_join_key_makes_a_join_configuration() {
        let Document::Join(c) = join("").unwrap() else {
            panic!("not a join");
        };
        assert_eq!(c.join.role, Role::Worker);
        assert!(!format!("{c:?}").contains("0123456789abcdef"));
        assert!(matches!(
            Document::parse("{}\n").unwrap(),
            Document::Install(_)
        ));
    }

    /// A pipe from a failed `node add` leaves an empty file, which must not install a new cluster.
    #[test]
    fn an_empty_configuration_is_refused() {
        for yaml in ["", "\n", "# nothing yet\n"] {
            assert!(Document::parse(yaml).is_err(), "{yaml:?}");
        }
    }

    #[test]
    fn join_rejects_what_does_not_fit() {
        assert!(join("host: {tlsSan: [k8s.example.com]}\n").is_err());
        assert!(join("  tokenFile: /etc/zeatend/join-token\n").is_err());
        // Bootstrap tokens cannot join servers.
        let err = join("  role: server\n").unwrap_err();
        assert!(matches!(err, PlanError::BootstrapTokenForServer), "{err}");
        let server = Document::parse(&format!(
            "distribution: rke2\njoin:\n  server: https://10.0.0.5:9345\n  role: server\n  token: K10{HASH}::server:s3cret\n"
        ));
        assert!(matches!(server, Ok(Document::Join(_))), "{server:?}");
        let solo = Document::parse(&format!(
            "distribution: kubesolo\njoin:\n  server: https://10.0.0.5:6443\n  token: K10{HASH}::abcdef.0123456789abcdef\n"
        ));
        assert!(solo.is_err());
    }

    #[test]
    fn k3s_takes_workers_and_servers() {
        let worker = Document::parse(&format!(
            "join:\n  server: https://10.0.0.5:6443\n  token: K10{HASH}::abcdef.0123456789abcdef\n"
        ));
        let Ok(Document::Join(worker)) = worker else {
            panic!("{worker:?}");
        };
        assert_eq!(worker.distribution, Distribution::K3s);
        let server = Document::parse(&format!(
            "join:\n  server: https://10.0.0.5:6443\n  role: server\n  token: K10{HASH}::server:s3cret\n"
        ));
        assert!(
            matches!(&server, Ok(Document::Join(c)) if c.join.role == Role::Server),
            "{server:?}"
        );
    }

    #[test]
    fn only_k3s_takes_cluster_init() {
        assert!(Config::parse("clusterInit: true\n").unwrap().cluster_init);
        for distribution in ["rke2", "kubesolo"] {
            let err = Config::parse(&format!(
                "distribution: {distribution}\nclusterInit: true\n"
            ))
            .unwrap_err();
            assert!(err.to_string().contains("only K3s"), "{err}");
        }
    }

    #[test]
    fn a_release_override_must_match_the_distribution() {
        let k3s = Config::parse("version: v1.37.1+k3s1\n").unwrap();
        assert_eq!(k3s.version.as_deref(), Some("v1.37.1+k3s1"));
        assert!(Config::parse("version: v1.37.1+rke2r1\n").is_err());
        let rke2 = Config::parse("distribution: rke2\nversion: v1.37.1+rke2r1\n").unwrap();
        assert_eq!(rke2.version.as_deref(), Some("v1.37.1+rke2r1"));
        assert!(Config::parse("distribution: rke2\nversion: v1.37.1+k3s1\n").is_err());
        let err = Config::parse("distribution: kubesolo\nversion: v1.37.1+k3s1\n").unwrap_err();
        assert!(err.to_string().contains("remove version"), "{err}");
        for bad in ["stable", "1.37.1+k3s1", "v1.37+k3s1", "v1.37.1"] {
            let err = Config::parse(&format!("version: {bad}\n")).unwrap_err();
            assert!(
                err.to_string().contains("not a K3s release tag"),
                "{bad}: {err}"
            );
        }
        // The keys of each distribution's release are gone.
        assert!(Config::parse("k3sVersion: v1.37.1+k3s1\n").is_err());
    }

    #[test]
    fn server_urls_and_tokens() {
        assert_eq!(
            server_address("https://10.0.0.5:9345", 6443).unwrap(),
            ("10.0.0.5".to_owned(), 9345)
        );
        assert_eq!(
            server_address("https://[fd00::5]:9345/", 9345).unwrap(),
            ("fd00::5".to_owned(), 9345)
        );
        assert_eq!(
            server_address("https://k8s.example.com", 6443).unwrap(),
            ("k8s.example.com".to_owned(), 6443)
        );
        for bad in [
            "http://10.0.0.5:9345",
            "https://10.0.0.5:9345/v1",
            "https://:9345",
            "https://fd00::5",
        ] {
            assert!(server_address(bad, 9345).is_err(), "{bad}");
        }
        let worker = format!("K10{HASH}::abcdef.0123456789abcdef");
        check_token(&worker, Role::Worker).unwrap();
        assert!(matches!(
            check_token(&worker, Role::Server),
            Err(PlanError::BootstrapTokenForServer)
        ));
        check_token(&format!("K10{HASH}::server:x"), Role::Server).unwrap();
    }

    #[test]
    fn disable_names_components_the_distribution_packages() {
        let k3s = Config::parse("disable: [traefik, metrics-server, local-storage]\n").unwrap();
        assert_eq!(
            k3s.disable,
            [
                Component::Traefik,
                Component::MetricsServer,
                Component::LocalStorage
            ]
        );
        assert!(Config::parse("disable: [servicelb]\n").is_err());
        assert!(Config::parse("distribution: rke2\ndisable: [traefik, metrics-server]\n").is_ok());
        assert!(Config::parse("distribution: rke2\ndisable: [local-storage]\n").is_err());
        assert!(Config::parse("distribution: kubesolo\ndisable: [traefik]\n").is_err());
        assert!(join("disable: [traefik]\n").is_err());
        let server = Document::parse(&format!(
            "distribution: rke2\njoin:\n  server: https://10.0.0.5:9345\n  role: server\n  token: K10{HASH}::server:x\ndisable: [traefik]\n"
        ));
        assert!(matches!(server, Ok(Document::Join(c)) if c.disable == [Component::Traefik]));
    }

    const AUTHENTICATION: &str = "apiServer:\n  authenticationConfig:\n    apiVersion: apiserver.config.k8s.io/v1\n    kind: AuthenticationConfiguration\n    jwt:\n      - issuer: {url: \"https://identity.example.com\", audiences: [kubernetes]}\n        claimMappings: {username: {claim: sub, prefix: \"zeabur:\"}}\n";

    #[test]
    fn an_authentication_config_applies_to_servers() {
        for distribution in ["k3s", "rke2", "kubesolo"] {
            let c =
                Config::parse(&format!("distribution: {distribution}\n{AUTHENTICATION}")).unwrap();
            assert!(!c.api_server.is_empty());
        }
        assert!(
            Config::parse(&AUTHENTICATION.replace("config.k8s.io/v1", "config.k8s.io/v1beta1"))
                .is_err()
        );
        let err = join(AUTHENTICATION).unwrap_err();
        assert!(err.to_string().contains("applies to servers"), "{err}");
        let server = Document::parse(&format!(
            "distribution: rke2\njoin:\n  server: https://10.0.0.5:9345\n  role: server\n  token: K10{HASH}::server:x\n{AUTHENTICATION}"
        ));
        assert!(matches!(server, Ok(Document::Join(c)) if !c.api_server.is_empty()));
    }

    #[test]
    fn telemetry_takes_the_values_of_the_environment_variable_and_the_old_booleans() {
        let on = |yaml: &str| Config::parse(yaml).unwrap().telemetry;
        assert_eq!(on("{}\n"), None);
        assert_eq!(on("telemetry: on\n"), Some(Switch::On));
        assert_eq!(on("telemetry: off\n"), Some(Switch::Off));
        assert_eq!(on("telemetry: debug\n"), Some(Switch::Debug));
        assert_eq!(on("telemetry: \"Off\"\n"), Some(Switch::Off));
        assert_eq!(on("telemetry: true\n"), Some(Switch::On));
        assert_eq!(on("telemetry: false\n"), Some(Switch::Off));
        assert!(Config::parse("telemetry: maybe\n").is_err());
        let joined = join("telemetry: debug\n").unwrap();
        assert_eq!(joined.telemetry(), Some(Switch::Debug));
    }
}
