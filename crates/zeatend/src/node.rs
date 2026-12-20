//! `node add`, run on a server of a K3s or RKE2 cluster: what a new VM needs to join it.
//!
//! A worker gets a bootstrap token that expires, made by `k3s token create` or
//! `rke2 token create` (<https://docs.k3s.io/cli/token>). A server gets the cluster's server token,
//! which a bootstrap token cannot replace. A K3s server joins only a cluster on etcd
//! (<https://docs.k3s.io/datastore/ha-embedded>). The new VM's own `zeatend plan` then checks the
//! ports and the round-trip time to this server before it joins.
//!
//! `node join`, run on the new VM, receives the configuration from a pipe and writes it.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use k8s_openapi::List;
use k8s_openapi::api::core::v1::Node;
use zeatend_host::kubectl::Kubectl;
use zeatend_host::{cmd, facts, files};
use zeatend_plan::authentication::{self, ApiServer};
use zeatend_plan::cluster::{self, Rancher};
use zeatend_plan::config::{Component, Document, JoinCluster, Role};
use zeatend_plan::token::JoinToken;
use zeatend_plan::{PlanError, join, ports};

use crate::load::{self, Source};
use crate::{InstallError, output};

/// What `node add` takes from the command line.
#[derive(Debug, Clone)]
pub(crate) struct AddOptions {
    pub(crate) role: Role,
    /// The address the new VM reaches this server at.
    pub(crate) address: Option<String>,
    /// How long a worker's token can join nodes.
    pub(crate) ttl: Duration,
    /// This server's configuration, when it does not turn on `storage.longhorn`.
    pub(crate) unprepared: Option<Unprepared>,
}

/// The configuration this server needs for `storage.longhorn`.
#[derive(Debug, Clone)]
pub(crate) struct Unprepared {
    /// The file `zeatend apply` reads.
    path: PathBuf,
    file: LonghornFile,
}

#[derive(Debug, Clone)]
enum LonghornFile {
    Existing,
    Create(String),
    // The installer's inline token must never reach the instructions on stderr.
    Manual,
}

/// What this server needs for `storage.longhorn`; `None` when its configuration turns it on.
pub(crate) fn unprepared(
    path: &Path,
    mut document: Document,
    source: Source,
) -> Result<Option<Unprepared>, InstallError> {
    let storage = match &mut document {
        Document::Install(config) => &mut config.storage,
        Document::Join(config) => &mut config.storage,
    };
    if storage.longhorn {
        return Ok(None);
    }
    storage.longhorn = true;
    let file = match source {
        Source::File => LonghornFile::Existing,
        _ if matches!(&document, Document::Join(config) if config.join.token.is_some()) => {
            LonghornFile::Manual
        }
        Source::Installer | Source::Defaults => LonghornFile::Create(yaml(&document)?),
    };
    Ok(Some(Unprepared {
        path: path.to_path_buf(),
        file,
    }))
}

fn yaml(document: &Document) -> Result<String, InstallError> {
    match document {
        Document::Install(config) => serde_saphyr::to_string(config),
        Document::Join(config) => serde_saphyr::to_string(config),
    }
    .map_err(|e| InstallError::Serialize {
        what: "configuration",
        reason: e.to_string(),
    })
}

/// The distribution of this server: the one whose admin kubeconfig is here.
fn server_distribution() -> Result<Rancher, InstallError> {
    Rancher::ALL
        .into_iter()
        .find(|d| Path::new(d.distribution().layout().admin_kubeconfig).exists())
        .ok_or_else(|| {
            let kubesolo = Path::new(zeatend_plan::kubesolo::CONFIG_FILE).exists();
            if kubesolo {
                InstallError::KubeSoloTakesNoNodes
            } else {
                InstallError::NotAServer
            }
        })
}

pub(crate) async fn add(options: &AddOptions) -> Result<(), InstallError> {
    let distribution = server_distribution()?;
    let layout = distribution.distribution().layout();
    let kubectl = Kubectl::admin(distribution.distribution());
    let nodes: List<Node> = kubectl.raw("/api/v1/nodes").await?;
    let nodes = nodes.items;
    if options.role == Role::Server && !nodes.iter().any(crate::join::etcd_member) {
        return Err(InstallError::K3sWithoutEtcd);
    }
    let own_network = std::fs::read_to_string(zeatend_plan::k3s::CONFIG_FILE)
        .is_ok_and(|config| zeatend_plan::k3s::runs_own_network(&config));
    if options.role == Role::Server && distribution == Rancher::K3s && own_network {
        return Err(InstallError::K3sOwnNetwork);
    }
    let address = if let Some(address) = &options.address {
        address.clone()
    } else {
        let name = facts::read(None)
            .await?
            .node_name
            .ok_or(InstallError::NoNodeName)?;
        nodes
            .iter()
            .find(|n| n.metadata.name.as_ref() == Some(&name))
            .and_then(internal_ip)
            .ok_or_else(|| InstallError::NoInternalIp(name.clone()))?
    };
    let snapshot = inventory(&kubectl, distribution, &nodes).await?;
    if options.role == Role::Worker {
        crate::doctor::worker::remember(layout.state_dir, &nodes)?;
    }
    let token = match options.role {
        Role::Worker => {
            let ttl = format!("{}s", options.ttl.as_secs());
            let out = cmd::run(
                layout.binary,
                &[
                    "token",
                    "create",
                    "--ttl",
                    &ttl,
                    "--description",
                    "zeatend node add",
                ],
                None,
            )
            .await?;
            Token::Bootstrap(out.trim().to_owned())
        }
        Role::Server => {
            let file = distribution.paths().server_token_file;
            let text = String::from_utf8(files::read_secret(Path::new(file))?)
                .map_err(|_e| InstallError::NotText(file.into()))?;
            Token::Server(text.trim().to_owned())
        }
    };

    // A server turns off what this one turns off and trusts the issuers this one trusts. A
    // worker deploys no packaged components and serves no Kubernetes API.
    let (disable, api_server) = match options.role {
        Role::Server => {
            let path = format!("{}/config.yaml", layout.config_dir);
            let config = std::fs::read_to_string(&path).map_err(InstallError::io(&path))?;
            let api_server = match cluster::authentication_config(&config)? {
                Some(path) => authentication::read(
                    &std::fs::read_to_string(&path).map_err(InstallError::io(&path))?,
                )?,
                None => ApiServer::default(),
            };
            (
                cluster::disabled_components(distribution.into(), &config)?,
                api_server,
            )
        }
        Role::Worker => (Vec::new(), ApiServer::default()),
    };
    let instructions_for = Instructions {
        distribution,
        server: &ports::api_server_url(&address, distribution.join_port()),
        role: options.role,
        token: &token,
        version: Some(&snapshot.version),
        snapshot: Some(&snapshot),
        node_names: &nodes
            .iter()
            .filter_map(|n| n.metadata.name.as_deref())
            .collect::<Vec<_>>(),
        disable: &disable,
        api_server: &api_server,
        unprepared: options.unprepared.as_ref(),
        ttl: options.ttl,
        address: options.address.as_deref(),
    };
    // The configuration holds the token, so it alone goes to stdout: a pipe carries it to the new
    // server and nothing prints it.
    output::err(instructions(&instructions_for).trim_end());
    output::stdout(&config(&instructions_for)?);
    Ok(())
}

async fn inventory(
    kubectl: &Kubectl,
    distribution: Rancher,
    nodes: &[Node],
) -> Result<JoinCluster, InstallError> {
    let info: k8s_openapi::apimachinery::pkg::version::Info = kubectl.raw("/version").await?;
    zeatend_plan::config::check_version(distribution.into(), Some(&info.git_version))?;
    Ok(JoinCluster {
        distribution: distribution.into(),
        version: info.git_version,
        etcd: nodes.iter().any(crate::join::etcd_member),
        node_uids: nodes
            .iter()
            .filter_map(|n| n.metadata.uid.clone())
            .collect(),
    })
}

fn internal_ip(node: &Node) -> Option<String> {
    node.status
        .as_ref()?
        .addresses
        .as_ref()?
        .iter()
        .find(|a| a.type_ == "InternalIP")
        .map(|a| a.address.clone())
}

/// The token a new node joins with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A bootstrap token, `K10<ca-hash>::<id>.<secret>`: it joins workers until it expires.
    Bootstrap(String),
    /// The cluster's server token: it joins servers and workers and does not expire.
    Server(String),
}

impl Token {
    fn text(&self) -> &str {
        match self {
            Self::Bootstrap(t) | Self::Server(t) => t,
        }
    }

    /// The id of a bootstrap token, which `token delete` takes.
    fn bootstrap_id(&self) -> Option<&str> {
        match self {
            Self::Bootstrap(t) => JoinToken::parse(t).ok()?.bootstrap_id(),
            Self::Server(_) => None,
        }
    }
}

/// What `node add` prints.
#[derive(Debug)]
struct Instructions<'a> {
    distribution: Rancher,
    /// The URL the new VM joins through.
    server: &'a str,
    role: Role,
    token: &'a Token,
    snapshot: Option<&'a JoinCluster>,
    /// The cluster's running release.
    ///
    /// The configuration names it only when it is not this zeatend's pinned release, so the new
    /// node installs it too. Otherwise the node follows the pin, also when a newer zeatend
    /// upgrades the cluster.
    version: Option<&'a str>,
    /// The cluster's nodes, whose names the new node does not take.
    node_names: &'a [&'a str],
    /// The packaged components that a new server turns off, as this one does.
    disable: &'a [Component],
    /// The `apiServer` section of a new server, the same as this one's.
    api_server: &'a ApiServer,
    /// This server's configuration, when it does not turn on `storage.longhorn`.
    unprepared: Option<&'a Unprepared>,
    ttl: Duration,
    /// The `--address` given to `node add`.
    address: Option<&'a str>,
}

fn push(text: &mut String, line: &str) {
    text.push_str(line);
    text.push('\n');
}

/// What `node add` prints on stderr: the steps around the configuration, without the token.
fn instructions(i: &Instructions<'_>) -> String {
    let mut text = String::new();
    push(
        &mut text,
        &format!(
            "Add a {} to this cluster through {}.",
            i.role.as_str(),
            i.server
        ),
    );
    push(&mut text, "");
    push(&mut text, "Before you start");
    for advice in join::advice(i.distribution, i.role) {
        push(
            &mut text,
            &format!("  - {}", (crate::i18n::ENGLISH.finding)(&advice)),
        );
    }
    push(&mut text, "");
    push(
        &mut text,
        "The join configuration is on stdout. It holds the token: send it to the new VM through a \
         pipe, never through a chat or a ticket. With zeatend in /usr/local/bin on the new VM:",
    );
    push(&mut text, "");
    push(
        &mut text,
        &format!(
            "  ssh <this server> sudo {} | ssh <new VM> sudo zeatend node join",
            node_add(i)
        ),
    );
    push(&mut text, "");
    push(&mut text, "Then on the new VM, as root:");
    push(
        &mut text,
        "  zeatend plan    # what it installs, the distance to this server, the ports and warnings",
    );
    push(
        &mut text,
        &format!(
            "  zeatend apply   # installs {} and waits until the node is Ready",
            i.distribution.distribution().title()
        ),
    );
    push(&mut text, "");
    match i.token {
        Token::Bootstrap(_) => push(
            &mut text,
            &format!(
                "The token joins workers for {}. Revoke it once the node is Ready; the node \
                 keeps working without it.",
                duration(i.ttl)
            ),
        ),
        Token::Server(_) => push(
            &mut text,
            "This is the cluster's server token: it does not expire and joins servers and \
             workers. Keep it out of chats and tickets.",
        ),
    }
    push(&mut text, "");
    if let Some(unprepared) = i.unprepared {
        push_longhorn(&mut text, unprepared);
    }
    let layout = i.distribution.distribution().layout();
    push(&mut text, "When the node is Ready, here:");
    push(
        &mut text,
        &format!(
            "  {} --kubeconfig {} get nodes -o wide",
            layout.kubectl, layout.admin_kubeconfig
        ),
    );
    if let Some(id) = i.token.bootstrap_id() {
        push(
            &mut text,
            &format!(
                "  {} token delete {id}   # revokes the token",
                layout.binary
            ),
        );
        push(
            &mut text,
            "  zeatend doctor --node WORKER_NAME   # runs two temporary Pods",
        );
    }
    text
}

/// How to turn on `storage.longhorn` on this server, so it is prepared for a second node.
fn push_longhorn(text: &mut String, unprepared: &Unprepared) {
    let path = unprepared.path.display();
    let apply = if unprepared.path == Path::new(load::DEFAULT_CONFIG) {
        "zeatend apply".to_owned()
    } else {
        format!("zeatend apply --config {path}")
    };
    push(
        text,
        "With a second node, the Zeabur catalog recommends Longhorn, which needs every node \
         prepared.",
    );
    match &unprepared.file {
        LonghornFile::Existing | LonghornFile::Manual => {
            if matches!(unprepared.file, LonghornFile::Manual) {
                push(
                    text,
                    &format!(
                        "Create {path} with mode 0600. Preserve this server's settings, \
                         including the private join section from {}. The token is hidden.",
                        zeatend_plan::installer::CONFIG_FILE
                    ),
                );
            }
            push(
                text,
                &format!("Here, add these lines to {path} and run {apply}:"),
            );
            push(text, "  storage:");
            push(text, "    longhorn: true");
        }
        LonghornFile::Create(file) => {
            push(
                text,
                &format!(
                    "Here, write this to {path} with mode 0600 and run {apply}. It keeps the \
                     settings this server runs on and adds storage.longhorn:"
                ),
            );
            for line in file.lines() {
                push(text, &format!("  {line}"));
            }
        }
    }
    push(text, "");
}

/// `node join`: writes the join configuration on stdin to `path`.
pub(crate) fn join(path: &Path) -> Result<(), InstallError> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(InstallError::NoPipe);
    }
    let mut text = String::new();
    stdin
        .read_to_string(&mut text)
        .map_err(InstallError::Stdin)?;
    receive(path, &text)?;
    let config = if path == Path::new(load::DEFAULT_CONFIG) {
        String::new()
    } else {
        format!(" --config {}", path.display())
    };
    output::err(&format!(
        "Wrote {}. Next, as root: zeatend plan{config}, then zeatend apply{config}.",
        path.display()
    ));
    Ok(())
}

/// Writes `text` to `path` with mode 0600 when it is a join configuration. A failed `node add`
/// at the other end of the pipe sends nothing, and that changes nothing here. A file that installs
/// a cluster is not replaced: the pipe went to the wrong host.
fn receive(path: &Path, text: &str) -> Result<(), InstallError> {
    if !matches!(Document::parse(text), Ok(Document::Join(_))) {
        return Err(InstallError::NotJoin);
    }
    if let Ok(existing) = std::fs::read_to_string(path)
        && matches!(Document::parse(&existing), Ok(Document::Install(_)))
    {
        return Err(InstallError::NotNewNode(path.to_owned()));
    }
    files::write(path, 0o600, text.as_bytes())?;
    Ok(())
}

/// The `node add` command with the options of this run, so the pipe makes the same configuration.
fn node_add(i: &Instructions<'_>) -> String {
    let role = match i.role {
        Role::Worker => format!("--ttl {}", duration(i.ttl)),
        Role::Server => "--role server".to_owned(),
    };
    i.address.map_or_else(
        || format!("zeatend node add {role}"),
        |address| format!("zeatend node add {role} --address {address}"),
    )
}

/// `30m`, `1h` or `1h30m`.
fn duration(ttl: Duration) -> String {
    let minutes = ttl.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m}m"),
    }
}

/// The join configuration the new node reads from `/etc/zeatend/config.yaml`, token included.
///
/// # Errors
///
/// When the `apiServer` section cannot be serialised.
fn config(i: &Instructions<'_>) -> Result<String, PlanError> {
    let distribution = i.distribution.distribution();
    let mut lines = vec![format!("distribution: {}", distribution.id())];
    if let Some(version) = i.version.filter(|v| *v != distribution.pinned_version()) {
        lines.push(format!("version: {version}"));
    }
    if !i.disable.is_empty() {
        let names: Vec<&str> = i.disable.iter().map(|c| c.name()).collect();
        lines.push(format!("disable: [{}]", names.join(", ")));
    }
    // The new node makes the cluster multi-node, where the Zeabur catalog recommends Longhorn.
    lines.extend(["storage:".to_owned(), "  longhorn: true".to_owned()]);
    lines.extend([
        "join:".to_owned(),
        format!("  server: {}", i.server),
        format!("  role: {}", i.role.as_str()),
        format!("  token: {}", i.token.text()),
    ]);
    if !i.node_names.is_empty() {
        lines.push(format!("  nodeNames: [{}]", i.node_names.join(", ")));
    }
    if let Some(snapshot) = i.snapshot {
        // JSON is a YAML flow mapping. Quote the values supplied by the API.
        let cluster =
            serde_json::to_string(snapshot).map_err(|e| PlanError::Config(e.to_string()))?;
        lines.push(format!("  cluster: {cluster}"));
    }
    lines.extend(i.api_server.yaml_lines()?);
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use zeatend_plan::cluster::Distribution;
    use zeatend_plan::config::JoinConfig;

    use super::*;

    const HASH: &str = "8a3f0e0c4b2d9a1e7f6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a39281706";

    #[test]
    fn the_address_is_the_first_internal_ip_of_the_node() {
        let node: Node = serde_json::from_str(include_str!("../fixtures/node.json")).unwrap();
        assert_eq!(internal_ip(&node).as_deref(), Some("10.0.0.5"));
        assert_eq!(internal_ip(&Node::default()), None);
    }

    fn worker_token() -> Token {
        Token::Bootstrap(format!("K10{HASH}::abcdef.0123456789abcdef"))
    }

    /// The configuration `node add` prints on stdout, as the new node reads it.
    fn pasted(i: &Instructions<'_>) -> JoinConfig {
        let yaml = config(i).unwrap();
        match Document::parse(&yaml).unwrap() {
            Document::Join(config) => config,
            Document::Install(_) => panic!("not a join: {yaml}"),
        }
    }

    #[test]
    fn what_node_add_prints_for_a_worker() {
        let i = Instructions {
            distribution: Rancher::K3s,
            server: "https://10.0.1.10:6443",
            role: Role::Worker,
            token: &worker_token(),
            version: Some("v1.37.1+k3s1"),
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl: Duration::from_hours(1),
            address: None,
        };
        let text = instructions(&i);
        assert_eq!(text, include_str!("../fixtures/node-add-worker.txt"));
        assert_eq!(
            config(&i).unwrap() + "\n",
            include_str!("../fixtures/node-add-worker.yaml")
        );
    }

    /// The token goes only to stdout, which a pipe carries to the new node; stderr, which an
    /// agent's transcript shows, names the bootstrap token by its id alone.
    #[test]
    fn the_instructions_never_hold_the_token() {
        let document = zeatend_plan::installer::document(&format!(
            "join:\n  server: https://10.0.1.11:6443\n  role: server\n  token: K10{HASH}::server:fedcba9876543210\n"
        ))
        .unwrap();
        let server = unprepared(Path::new(load::DEFAULT_CONFIG), document, Source::Installer)
            .unwrap()
            .unwrap();
        for (role, token) in [
            (Role::Worker, worker_token()),
            (
                Role::Server,
                Token::Server(format!("K10{HASH}::server:0123456789abcdef")),
            ),
        ] {
            let i = Instructions {
                distribution: Rancher::K3s,
                server: "https://10.0.1.10:6443",
                role,
                token: &token,
                version: None,
                snapshot: None,
                node_names: &["vps-1"],
                disable: &[],
                api_server: &ApiServer::default(),
                unprepared: Some(&server),
                ttl: Duration::from_hours(1),
                address: None,
            };
            let text = instructions(&i);
            assert!(!text.contains("0123456789abcdef"), "{text}");
            assert!(!text.contains("fedcba9876543210"), "{text}");
            assert!(text.contains(zeatend_plan::installer::CONFIG_FILE));
            assert!(text.contains("longhorn: true"));
            assert!(config(&i).unwrap().contains(token.text()));
        }
    }

    #[test]
    fn the_pasted_configuration_joins_the_cluster_at_its_release() {
        let i = Instructions {
            distribution: Rancher::Rke2,
            server: "https://10.0.1.10:9345",
            role: Role::Worker,
            token: &worker_token(),
            version: Some("v1.37.1+rke2r1"),
            snapshot: Some(&JoinCluster {
                distribution: Distribution::Rke2,
                version: "v1.37.1+rke2r1".to_owned(),
                etcd: true,
                node_uids: vec!["uid-1".to_owned()],
            }),
            node_names: &["vps-1", "vps-2"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl: Duration::from_mins(30),
            address: None,
        };
        let text = instructions(&i);
        let config = pasted(&i);
        assert_eq!(config.join.server, "https://10.0.1.10:9345");
        assert_eq!(config.join.role, Role::Worker);
        assert_eq!(config.join.node_names, ["vps-1", "vps-2"]);
        assert_eq!(config.join.cluster.as_ref(), i.snapshot);
        assert_eq!(config.disable, []);
        assert_eq!(config.version.as_deref(), Some("v1.37.1+rke2r1"));
        assert!(text.contains("joins workers for 30m"), "{text}");
        assert!(
            text.contains("/usr/local/bin/rke2 token delete abcdef"),
            "{text}"
        );
    }

    #[test]
    fn a_server_gets_the_server_token_and_no_revoke_line() {
        let api_server = authentication::read(
            "apiVersion: apiserver.config.k8s.io/v1\nkind: AuthenticationConfiguration\njwt:\n  \
             - issuer:\n      url: https://identity.example.com\n      audiences: [kubernetes]\n      \
             certificateAuthority: |\n        -----BEGIN CERTIFICATE-----\n        MIIB\n        \
             -----END CERTIFICATE-----\n    claimMappings:\n      username: {claim: preferred_username, \
             prefix: \"zeabur:\"}\n      groups: {claim: groups, prefix: \"zeabur:\"}\n",
        )
        .unwrap();
        let token = Token::Server(format!("K10{HASH}::server:0123456789abcdef"));
        let i = Instructions {
            distribution: Rancher::Rke2,
            server: "https://10.0.1.10:9345",
            role: Role::Server,
            token: &token,
            version: None,
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[Component::Traefik, Component::MetricsServer],
            api_server: &api_server,
            unprepared: None,
            ttl: Duration::from_hours(1),
            address: None,
        };
        let text = instructions(&i);
        let config = pasted(&i);
        assert_eq!(config.api_server, api_server);
        assert_eq!(config.join.role, Role::Server);
        assert_eq!(config.version.as_deref(), None);
        assert_eq!(
            config.disable,
            [Component::Traefik, Component::MetricsServer]
        );
        assert!(text.contains("does not expire"), "{text}");

        assert!(!text.contains("token delete"), "{text}");
        assert!(text.contains("three or more servers"), "{text}");
    }

    #[test]
    fn a_cluster_at_the_pin_gives_the_new_node_no_version_so_it_follows_the_pin() {
        let i = Instructions {
            distribution: Rancher::K3s,
            server: "https://10.0.1.10:6443",
            role: Role::Worker,
            token: &worker_token(),
            version: Some(Distribution::K3s.pinned_version()),
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl: Duration::from_hours(1),
            address: None,
        };
        let text = instructions(&i);
        assert_eq!(pasted(&i).version.as_deref(), None, "{text}");
    }

    fn longhorn_text(unprepared: &Unprepared) -> String {
        instructions(&Instructions {
            distribution: Rancher::Rke2,
            server: "https://10.0.1.10:9345",
            role: Role::Worker,
            token: &worker_token(),
            version: None,
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: Some(unprepared),
            ttl: Duration::from_hours(1),
            address: None,
        })
    }

    #[test]
    fn every_new_node_is_prepared_for_longhorn_and_so_is_this_one() {
        let document = Document::parse("distribution: rke2\n").unwrap();
        let unprepared = unprepared(Path::new(load::DEFAULT_CONFIG), document, Source::File)
            .unwrap()
            .unwrap();
        let text = longhorn_text(&unprepared);
        assert!(
            text.contains(
                "Here, add these lines to /etc/zeatend/config.yaml and run zeatend apply:"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_apply_command_names_a_config_file_other_than_the_default() {
        let document = Document::parse("distribution: rke2\n").unwrap();
        let unprepared = unprepared(Path::new("/root/zeatend.yaml"), document, Source::File)
            .unwrap()
            .unwrap();
        let text = longhorn_text(&unprepared);
        assert!(
            text.contains("and run zeatend apply --config /root/zeatend.yaml:"),
            "{text}"
        );
    }

    #[test]
    fn an_adopted_server_writes_the_installer_settings_with_longhorn() {
        let document = zeatend_plan::installer::document(
            "distribution: rke2\nrke2Version: v1.37.1+rke2r1\nhost:\n  nodeName: vps-1\n",
        )
        .unwrap();
        let unprepared = unprepared(Path::new(load::DEFAULT_CONFIG), document, Source::Installer)
            .unwrap()
            .unwrap();
        let LonghornFile::Create(file) = &unprepared.file else {
            panic!("expected a new configuration");
        };
        let Document::Install(config) = Document::parse(file).unwrap() else {
            panic!("an install: {file}");
        };
        assert_eq!(config.distribution, Distribution::Rke2);
        assert_eq!(config.version.as_deref(), Some("v1.37.1+rke2r1"));
        assert_eq!(config.host.node_name.as_deref(), Some("vps-1"));
        assert!(config.storage.longhorn);
        assert!(longhorn_text(&unprepared).contains("write this to /etc/zeatend/config.yaml"),);
    }

    #[test]
    fn an_installer_token_file_stays_in_the_longhorn_instructions() {
        let document = zeatend_plan::installer::document(
            "join:\n  server: https://10.0.1.11:6443\n  role: server\n  tokenFile: /etc/zeatend/join-token\n",
        )
        .unwrap();
        let server = unprepared(Path::new(load::DEFAULT_CONFIG), document, Source::Installer)
            .unwrap()
            .unwrap();
        assert!(longhorn_text(&server).contains("/etc/zeatend/join-token"));
    }

    #[test]
    fn a_server_with_longhorn_on_needs_nothing() {
        let document = Document::parse("storage:\n  longhorn: true\n").unwrap();
        assert!(
            unprepared(Path::new(load::DEFAULT_CONFIG), document, Source::File)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_prepared_server_gets_no_longhorn_step() {
        let i = Instructions {
            distribution: Rancher::K3s,
            server: "https://10.0.1.10:6443",
            role: Role::Worker,
            token: &worker_token(),
            version: None,
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl: Duration::from_hours(1),
            address: None,
        };
        let text = instructions(&i);
        assert!(pasted(&i).storage.longhorn, "{text}");
        assert!(!text.contains("Here, add these lines"), "{text}");
    }

    #[test]
    fn the_bootstrap_id_is_read_with_or_without_the_ca_hash() {
        assert_eq!(worker_token().bootstrap_id(), Some("abcdef"));
        assert_eq!(
            Token::Bootstrap("abcdef.0123456789abcdef".to_owned()).bootstrap_id(),
            Some("abcdef")
        );
    }

    fn pipe_line(role: Role, token: &Token, ttl: Duration, address: Option<&str>) -> String {
        let text = instructions(&Instructions {
            distribution: Rancher::K3s,
            server: "https://10.0.1.10:6443",
            role,
            token,
            version: None,
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl,
            address,
        });
        text.lines()
            .find(|l| l.contains("| ssh <new VM>"))
            .unwrap()
            .to_owned()
    }

    #[test]
    fn the_pipe_runs_node_add_with_the_same_options() {
        let server = pipe_line(
            Role::Server,
            &Token::Server("K10abc::server:secret".to_owned()),
            Duration::from_hours(1),
            Some("203.0.113.5"),
        );
        assert!(
            server.contains("sudo zeatend node add --role server --address 203.0.113.5 |"),
            "{server}"
        );
        let worker = pipe_line(Role::Worker, &worker_token(), Duration::from_mins(90), None);
        assert!(
            worker.contains("sudo zeatend node add --ttl 1h30m |"),
            "{worker}"
        );
        assert_eq!(crate::parse_ttl("1h30m"), Ok(Duration::from_mins(90)));
    }

    fn join_config() -> String {
        config(&Instructions {
            distribution: Rancher::K3s,
            server: "https://10.0.1.10:6443",
            role: Role::Worker,
            token: &worker_token(),
            version: None,
            snapshot: None,
            node_names: &["vps-1"],
            disable: &[],
            api_server: &ApiServer::default(),
            unprepared: None,
            ttl: Duration::from_hours(1),
            address: None,
        })
        .unwrap()
    }

    #[test]
    fn node_join_writes_the_configuration_for_root_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zeatend/config.yaml");
        receive(&path, &join_config()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), join_config());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        load::document(&path).unwrap();
    }

    /// A failed `node add` sends nothing, or an error that is not a configuration.
    #[test]
    fn node_join_keeps_the_file_when_the_pipe_brings_no_join_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        receive(&path, &join_config()).unwrap();
        for text in [
            "",
            "distribution: k3s\n",
            "Error: no K3s or RKE2 admin kubeconfig here\n",
        ] {
            assert!(
                matches!(receive(&path, text), Err(InstallError::NotJoin)),
                "{text:?}"
            );
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), join_config());
    }

    #[test]
    fn node_join_does_not_replace_the_configuration_of_an_installed_node() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "distribution: rke2\n").unwrap();
        assert!(matches!(
            receive(&path, &join_config()),
            Err(InstallError::NotNewNode(_))
        ));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "distribution: rke2\n"
        );
    }
}
