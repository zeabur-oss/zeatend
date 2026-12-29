# Changelog

All notable changes to Zeabur Zeatend. Versions follow [Semantic Versioning](https://semver.org/); each section comes from the change files in `.changeset/` (CONTRIBUTING.md, "Releases").

## 0.3.0 (2026-12-29)

### Breaking Changes

#### Zeatend no longer installs KubeSolo

Zeatend now installs, upgrades, checks and removes K3s and RKE2 only. `distribution: kubesolo` is an error.

A KubeSolo cluster that Zeatend set up keeps running. To upgrade or uninstall it, use Zeatend 0.2.1. To set up a new KubeSolo cluster, use [KubeSolo's own installer](https://github.com/portainer/kubesolo).

K3s and RKE2 hosts need no manual step. On Ubuntu 26.04 and other hosts where Zeatend installed an AppArmor profile, the next `apply` updates the profile and restarts K3s or RKE2 once.

### Features

#### Refuse new externalIPs on Services

A Service with `externalIPs` can take traffic meant for another address. K3s and RKE2 servers now refuse new ones, through Kubernetes' own `DenyServiceExternalIPs`. Existing `externalIPs` keep working. Use an Ingress or a Service of type LoadBalancer instead.

On an existing server, run `apply` once to turn it on. The plan lists the change to `config.yaml`, and the service restarts.

### Fixes

#### The docs show how to restore K3s to a new server

"Back up" now has the steps to restore K3s on SQLite to a new server: put the datastore and the token in place first, then run `zeatend apply`.

#### Configuration errors no longer quote the file

An error in a configuration file names the line, the column and the cause, without an excerpt, so you can share it. Zeatend also passes proxy settings to the install unit in a file that only root can read.

The JSON plan excludes registry passwords from file digests for K3s and RKE2. `apply` reads the current password from the host.

#### Check node readiness and volume locations again on retry

On the first K3s or RKE2 server, `apply` checks that the node is Ready even when the service already runs. The readiness timeout also covers a stalled check.

Before stopping a node, `uninstall` checks both the original and temporary volume folders for mounts, lookup errors and conflicts left by an interrupted uninstall.

After an interrupted upgrade, Zeatend checks the installed binary's version. Run `apply` with that version to finish the upgrade and update the record. Zeatend extracts RKE2 again if its server or agent unit is missing.

A reviewed plan still applies after a planned removal has finished. Zeatend checks that the file is gone. Requests to update Canal have a ten-second timeout. Run `apply` again to finish the update.

When no distribution remains, `uninstall` names the shared paths it keeps. It removes only routes that the network plugin made or whose interface is gone, and lists the routes it keeps.

On IPv6-only RKE2 nodes the join plan shows the `::1 localhost` entry to add.

## 0.2.1 (2026-12-21)

### Features

#### `zeatend guide` is gone; the docs are the guide

Agents read the Markdown pages of the docs at https://oss.zeabur.com/llms.txt instead of `zeatend guide`. The `next` of a JSON error now holds the address of the docs page that covers the problem, and the Zeatend skill links to the pages.

## 0.2.0 (2026-12-20)

### Breaking Changes

#### Zeatend no longer takes over zeabur-installer installations

If you rely on `/etc/zeabur-installer/config.yaml`, you can upgrade to Zeatend v0.1.8 first and run `zeatend plan` to review the plan with the old settings. This command does not create a new configuration file.

Before upgrading to v0.2.0, create `/etc/zeatend/config.yaml` or select a Zeatend file with `--config`. Match the existing distribution, version, node role and disabled components. On a joined node, keep the join settings and use `join.tokenFile` for the token. After upgrading, run `zeatend plan` and review the changes before applying.

With only the old file present, Zeatend stops before using K3s defaults. It no longer imports installer records, runs the old KubeSolo webhook or manages installer-specific files on uninstall. Hosts that already have a Zeatend configuration use it as before.

#### K3s and RKE2 joins require a token with the cluster CA hash

Use the full `K10<ca-hash>::<credentials>` token in `join.token` or `join.tokenFile`. Zeatend rejects short tokens even when you run `plan` or `apply` again on a joined node. Running services keep their existing configuration.

For a new worker, run `zeatend node add` on a server. For another server, use `zeatend node add --role server`. On an existing worker, Zeatend also checks that the configured token matches the installed token. Changing only the configuration does not migrate a worker that joined with a short token.

### Features

#### Check a host before it joins a cluster

`zeatend plan --output json` now includes a `preflight` list with each check, its status and a suggested fix. A blocker returns a failed exit status. Generate a fresh configuration with `zeatend node add` to include the cluster release, node identities and etcd status.

Run `zeatend doctor --node NAME` on the server after a worker joins. It reports the change in allocatable CPU and memory, schedules two temporary Pods on separate nodes, tests traffic both ways and removes the test namespace.

#### `node add` prints only the join configuration on stdout, and `node join` receives it

The configuration, with its join token, is the only thing on stdout, so a pipe carries it from a cluster server to the new server without showing the token: `ssh <server> sudo zeatend node add | ssh <new-server> sudo zeatend node join`. The steps around it and the token's id go to stderr. The copy-and-paste heredoc is gone.

The new `node join` reads the configuration from stdin and writes it to the configuration file with mode 0600. It writes nothing unless it receives a join configuration, and it does not replace the configuration of an installed node.

An empty configuration file is now an error instead of the defaults. Write `{}` for the defaults.

### Fixes

#### Warn before K3s overwrites service environment settings

`zeatend plan` warns when the K3s installer will replace a nonempty service environment file. Keep credentials for scheduled etcd snapshot uploads in a separate `EnvironmentFile` loaded by a systemd drop-in.

#### Kubernetes v1.37.4 on K3s and RKE2

New K3s clusters install `v1.37.4+k3s1` and new RKE2 clusters install `v1.37.4+rke2r1`, both with Kubernetes v1.37.4, which fixes CVE-2026-78663, CVE-2026-78661 and CVE-2026-97045 in golang.org/x/net and golang.org/x/text. KubeSolo hosts stay on `v1.3.2` with Kubernetes 1.36.6.

#### `zeatend guide` for agents, and no install screens without a terminal

`zeatend guide` lists the topics and rules, and `zeatend guide TOPIC` prints the steps to install, join, add a node, check, uninstall and read the output. The text is part of the binary, so it matches the version. `zeatend` with no command and no terminal on stdin, stderr or stdout now exits 4 and points to `zeatend guide`, where it printed another message and exited 2.

#### `--output json` for `plan`, `apply` and `doctor`, and JSON errors

`zeatend plan --json` and `zeatend apply --json` are now `--output json`, and `--json` is gone: change the scripts that use it. `zeatend doctor --output json` prints one report with its status, exit code and checks. With `--output json`, an error is one JSON object on stderr with `kind`, `detail` and `next`. Exit codes are now the same for every command: 2 when it failed or its command line is invalid, 3 when a download cannot be reached or `doctor` cannot run, and 4 when the person has to decide; they were 1 before.

## 0.1.8 (2026-12-15)

### Fixes

#### K3s servers and agents start at boot after an upgrade

An upgrade could leave a running service disabled. Run `zeatend apply` again to restore startup at boot without restarting an otherwise unchanged service. `zeatend doctor` now warns when the service is disabled.

## 0.1.7 (2026-12-12)

### Fixes

#### Reconnecting to an install redraws the screen in batches

Zeatend limits the number of journal lines waiting for the screen and reads the remaining output a line at a time when the install ends.

#### Release signatures go to Rekor v2

The signatures of Zeatend's release files are now recorded in Sigstore's Rekor v2 log, with a timestamp from Sigstore's timestamp authority. To verify them, use cosign 3.0.5 or later. The verification commands do not change, and earlier releases still verify.

## 0.1.6 (2026-12-08)

### Fixes

#### The host checks warn about DNS search domains that answer names that do not exist

`plan`, `apply` and `doctor` look up a made-up name under each `search` domain of `/etc/resolv.conf`. When its DNS answers without NXDOMAIN, as if the name exists, they warn and name the domain: Pods try each search domain first, and the musl resolver of Alpine images and Zeabur Builder then can't find names such as `api.github.com`. Remove the domain from the host's resolver configuration.

#### K3s, RKE2 and KubeSolo clusters install releases with security fixes

New K3s clusters install `v1.37.3+k3s1`, with runc v1.5.3, and new RKE2 clusters install `v1.37.3+rke2r1`, with runc v1.4.4. Both runc releases fix CVE-2026-119101, which let a malicious image use crafted symlinks to reach the host. New KubeSolo clusters install `v1.3.2`, which rebuilds KubeSolo with Go 1.26.11 and Alpine 3.23 to fix the CVEs in `v1.3.1`; it still installs Kubernetes 1.36.6. A cluster that zeatend installed before keeps its version: upgrade it with the upgrade steps of its distribution.

## 0.1.5 (2026-12-06)

### Fixes

#### Clearer wording on the screens and in the checks

The screens, host checks and messages of zeatend are reworded in English, Traditional Chinese and Simplified Chinese, so that each language reads like a localized product instead of casual speech. A warning in a Chinese check list now reads 警告. No command, option or behavior changes.

#### Sizes in bytes and times in milliseconds in the plan JSON, and one telemetry switch

`zeatend plan --json` and the plan file that `zeatend apply --plan` reads now write every size in bytes and every time in milliseconds, with the unit in the field name: `memoryBytes`, `gomemlimitBytes`, `freeBytes`, `medianMs` and the like. A plan file written by an older zeatend no longer applies: run `zeatend plan --json` again. The `telemetry` key of the configuration file takes `on`, `off` or `debug`, the same values as `ZEATEND_TELEMETRY`; `true` and `false` still work as `on` and `off`.

#### Add K3s servers on embedded etcd

`clusterInit: true` in the configuration of a K3s server keeps the cluster's data in embedded etcd. On an installed server, the next `apply` restarts K3s, which moves the data from SQLite to etcd. `zeatend node add --role server` then prints the configuration and server token for another K3s server, and stops on SQLite with what to change. `zeatend doctor` on a server reports the etcd members whose nodes are not Ready, and warns about a control plane of two servers.

## 0.1.4 (2026-12-02)

### Fixes

#### Servers advertise the address of `network.interface`

With `network.interface`, a server now also writes `advertise-address`, the interface's address in the family of the service network: IPv6 when `service-cidr` starts with an IPv6 range or the interface has no IPv4 address, else IPv4. Before, the API server advertised its public address, and pods that reached the `kubernetes` Service timed out when 6443 was closed on the public interface.

#### Restart Canal when its interface changes

Canal's pods read `network.interface` only when they start, and the RKE2 chart doesn't restart them when it changes. A first RKE2 server could keep flannel on the default route, and a changed or removed `network.interface` stayed on the old interface. `apply` on an RKE2 server now waits until Canal's `ConfigMap` has the interface, then restarts Canal on each node, one at a time, when its pods started with another one.

#### Stop when iptables-save can't read the host's rules

A new host check runs `iptables-save` and `ip6tables-save`. When either fails, as it does on rules Tailscale writes in its nftables mode, `plan` shows the error and `apply` stops: Calico and kube-proxy read the rules the same way and would not start. The private network page says to run Tailscale in its iptables mode on cluster nodes.

#### Choose the K3s memory preset

`memory.preset` in the configuration sets the memory kept for K3s: `small`, `medium`, `large` or `custom`. `large` and `custom` set `MemoryHigh` on the `k3s` service to `kube-reserved`, and `GOMEMLIMIT` to 90% of that budget less what containerd uses. Without a preset, a host gets the same values as before. `zeatend doctor` reads the server's Go GC metrics, warns when `GOMEMLIMIT` holds the heap below twice its live objects, and names the preset that fits.

#### Check that localhost is ::1 on IPv6-only RKE2 nodes

On an RKE2 node whose addresses are all IPv6, RKE2 runs etcd, the controller manager, the scheduler and kube-proxy on `::1`, and their health checks call `localhost`. Ubuntu's `/etc/hosts` maps `localhost` to `127.0.0.1` only, so the checks failed and the kubelet restarted these pods. The host checks now stop `apply` until `/etc/hosts` maps `localhost` to `::1`.

## 0.1.3 (2026-11-27)

### Features

#### Choose the network interface a node uses

The new setting `network.interface` names the interface a node uses for the cluster network, such as the private interface of a cloud VPC. zeatend takes the node addresses from it, sets the CNI on it (`flannel-iface` on K3s, Canal's interface on RKE2), keeps the default-route addresses as the node's external addresses, and uses it for the join and registry addresses. KubeSolo doesn't take it, and preflight refuses a Tailscale interface.

#### An uninstall sends its events

`zeatend uninstall` now sends `zeatend_plan`, `zeatend_apply_started` and `zeatend_apply_finished` with `action: uninstall`, before it removes anything, unless telemetry is off. See the experience program reference.

### Fixes

#### K3s and RKE2 nodes stop their pods before the host shuts down

The kubelet now takes part in a reboot or shutdown of the host, from a drop-in in the kubelet's configuration directory. It stops regular pods in the first 20 seconds and critical pods in the last 10, as a deletion stops them: `preStop` hooks run, then each container gets SIGTERM. Before, systemd stopped the containers itself and `preStop` hooks did not run.

#### Every node gets higher inotify limits

The containers of a node share the inotify limits of root on the host. With the kernel's 128 instances, the pods that start last after a reboot could fail with "too many open files". zeatend now writes `/etc/sysctl.d/60-zeatend-inotify.conf` on every server and every node that `node add` joins. It sets `fs.inotify.max_user_instances` to 1024 and raises `fs.inotify.max_user_watches` to 524288 when the host has less.

#### The docs say that KubeSolo enforces no network policies

KubeSolo's built-in bridge network enforces no network policies, so Zeabur OSS can't isolate its projects from each other on a KubeSolo host. The README, the overview and the install guide say so and point to K3s or RKE2 when projects must stay apart.

#### KubeSolo nodes take `host.nodeName`

A KubeSolo node now takes `host.nodeName` and the node-name field like a K3s or RKE2 node, and a host name made from an address becomes `node-` and six hex digits. KubeSolo v1.3.1 uses the configured name in kube-proxy. A KubeSolo node that is already installed keeps its name.

#### KubeSolo v1.3.1

zeatend installs KubeSolo v1.3.1, which still ships Kubernetes 1.36.6. It fixes an idle node that used about 1.3 CPU cores since v1.3.0, and aggregated APIs such as metrics-server that rejected the API server a year after the install ([release notes](https://github.com/portainer/kubesolo/releases/tag/v1.3.1)). `zeatend apply` on a KubeSolo v1.3.0 host upgrades it.

## 0.1.2 (2026-11-25)

### Features

#### `zeatend plan`, `zeatend apply` and the install screens join the experience program

They send the version, the distribution, the role, whether the run came from a command or the install screens, which host checks failed, and whether an install or join worked and at which step it stopped, with a random installation ID in `/etc/zeatend/installation-id`. They never send names, addresses, tokens, paths or error messages. `--no-telemetry`, `telemetry: false` in the configuration file, `DO_NOT_TRACK=1` or `ZEATEND_TELEMETRY=off` turns it off; `ZEATEND_TELEMETRY=debug` prints what would be sent. See the [experience program](https://oss.zeabur.com/docs/zeatend/reference/telemetry/) reference.

#### `zeatend node add` prepares the cluster for Longhorn

`zeatend node add` turns on `storage.longhorn` for each new node and, when this server does not have it, tells you to turn it on here too. With a second node, the Zeabur catalog recommends Longhorn, which needs every node prepared.

#### `apply` and `join` number their steps

`apply` and `join` print each step with its number, such as `==> 3/10 Writing the configuration files`. K3s and RKE2 installs download the release before they write any file.

#### Registry mirrors and an HTTPS proxy for servers that cannot reach GitHub

`registryMirrors` names the mirrors containerd pulls each registry's images from, `registryHosts` gives a mirror or registry a CA and credentials, and `proxy` sends zeatend's downloads and the node's pulls through an HTTPS proxy. `apply` writes them as `registries.yaml` on K3s and RKE2 and as containerd `hosts.toml` files on KubeSolo, and removes them again when they leave the configuration. containerd tries the registry itself after the mirrors. `zeatend doctor` checks that each mirror answers and, before an install, that the release downloads answer.

### Fixes

#### `--ttl` reads jiff's friendly format

`zeatend node add --ttl` still takes `30m` and `2h`, from `1m` to `24h`. It also takes `90s`, `1h30m`, `1.5h` and `2 hours`.

#### The plan warns when the node would be named `localhost`

`localhost` does not say which machine a warning is about. On K3s and RKE2 the note points to `host.nodeName` and the Node name field on the Access screen. On KubeSolo, which names the node after the host name, it says to change the host name before the install.

#### url 2.5.9 for RUSTSEC-2026-0592

The `url` crate is now 2.5.9, which fixes [RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html).

## 0.1.1 (2026-11-21)

### Features

#### `apiServer.authenticationConfig` sets the API server's authentication configuration

`apiServer.authenticationConfig` takes a Kubernetes `AuthenticationConfiguration`, such as the OpenID Connect issuers whose tokens the API server accepts. On a K3s, RKE2 or KubeSolo server, `apply` writes it to a file and gives the file to the API server, and writes it again when it changes. On K3s and RKE2, anonymous requests stay off unless the configuration says otherwise.

#### `storage.longhorn` prepares nodes for Longhorn

With `storage: {longhorn: true}`, `apply` installs the iSCSI initiator and the NFS client with apt or dnf, loads `iscsi_tcp` and `dm_crypt` at boot, enables `iscsid` and keeps multipathd off Longhorn's disks. `plan` lists what a node lacks, `zeatend doctor` reports it, and `zeatend node add` gives a new node the same `storage` setting. K3s and RKE2 only.

## 0.1.0 (2026-11-20)

### Features

#### `apply --plan` applies the plan you reviewed

`zeatend plan --json > plan.json` writes the plan, and `zeatend apply --plan plan.json` applies it. The plan holds the hash of each file it writes, the installed release and the install record as they were. When one of them changed since, or the plan made now writes something else, `apply` changes nothing and asks you to make and review the plan again. A file, release or record that the plan itself already left is fine, so a second `apply --plan` after an interruption goes on. The install screens pass the plan you confirmed to the install unit in the same way. `apply` without `--plan` plans and applies as before.

#### `apply` goes on after a disconnect

On a host with systemd, `zeatend apply` runs the install in the transient unit `zeatend-install-<id>.service` and shows its progress from the journal. When the SSH session ends, the install goes on; run `sudo zeatend apply` again to follow it. `apply --foreground` runs the install in the same process, as before, and `apply --json` prints the progress as JSON lines.

#### K3s and RKE2 keep their packaged components unless `disable` turns them off

K3s now runs its packaged Traefik, and RKE2 its default ingress controller, as upstream ships them. `disable: [traefik, metrics-server]` in the configuration turns them off for a cluster that runs its own; `local-storage` turns off K3s's local-path storage class. `apply` waits until the server has removed the components it turns off, and when you remove a component from the list, the next `apply` turns it on again. A server that joins takes the same list. On a cluster that zeabur-installer installed, `disable` starts as the list the installer turned off. On K3s, a network policy lets traffic reach Traefik's entry points, as RKE2's `cis` profile does.

#### `zeatend doctor` checks the host and the cluster

`sudo zeatend doctor` runs the host checks of `apply` and then checks the cluster on the host: the K3s, RKE2 or KubeSolo service, the API server, the install record, that the nodes are Ready, that each kubelet keeps at least the memory the OS needs at idle from pods, and, on a K3s or RKE2 server, that Secrets are stored encrypted. Each line that is not OK names the command to run. It exits 0 when all is well, 1 for a warning, 2 for something critical and 3 when the checks cannot run, as monitoring plugins do. A worker checks only its own node; run doctor on a server to check every node.

#### zeatend takes over a cluster that zeabur-installer installed

On a host where zeabur-installer installed K3s, RKE2 or KubeSolo, `zeatend plan`, `apply`, `doctor`, `node add` and `uninstall` work without a configuration of their own. With no `/etc/zeatend/config.yaml`, zeatend reads the distribution, the release, the host settings and the join section from `/etc/zeabur-installer/config.yaml`, and reads the installer's install record. `apply` keeps the components that the installer turned off, such as Traefik, local-storage and metrics-server, off. `uninstall` also removes the installer's state, kubeconfig and join token. What the installer put on the cluster, such as Zeabur, stays as it is.

`doctor` now names what wrote the install record, and `apply` no longer reinstalls KubeSolo on every run, because it read the version only from standard output, where KubeSolo does not print it.

#### `version` picks the K3s or RKE2 release

The configuration names a K3s or RKE2 release other than the pinned one with one key, `version`, such as `version: v1.37.1+k3s1` or `version: v1.37.1+rke2r1`. It must be a release tag of the configured distribution. A configuration that zeabur-installer wrote keeps working, as zeatend reads the installer's key for the installer's distribution.

#### Kubernetes 1.37 on K3s and RKE2

New K3s clusters install `v1.37.2+k3s1` and new RKE2 clusters install `v1.37.2+rke2r1`. KubeSolo has no 1.37 release yet, so KubeSolo hosts stay on `v1.3.0` with Kubernetes 1.36.6.

#### `zeatend node add` joins a new VM to a K3s or RKE2 cluster

Run `sudo zeatend node add` on a server. It prints the configuration and the commands that join a new VM, with a join token: for a worker, a bootstrap token from `k3s token create` or `rke2 token create` that expires after `--ttl` (1h by default); for another RKE2 server (`--role server`), the cluster's server token. The configuration names the cluster's nodes, so the new node takes a name of its own, and the cluster's release when it is not the one this zeatend pins, so the new node installs the same release. On the new VM, `zeatend plan` checks the ports and the round-trip time to the server, and warns above 10 ms and 50 ms, before `zeatend apply` joins it.

#### Host checks in 繁體中文 and 简体中文

`zeatend plan` and `zeatend apply` show the results of the host checks in English, 繁體中文 or 简体中文. The language comes from `LC_ALL`, `LC_MESSAGES` or `LANG`, and a `LANGUAGE` list such as `zh_TW:en` wins over them as in GNU gettext, unless the locale is `C`. Chinese needs a UTF-8 locale and a terminal other than the Linux console (`TERM=linux`); otherwise the text stays in English. The install unit of `apply` gets the session's locale and `TERM`, so it shows the same language.

In `plan --json` of a joining node, a port's `purpose` is now a key such as `kubernetesApi` instead of an English phrase.

#### Install screens in English, 繁體中文 and 简体中文

`sudo zeatend` with no command opens four screens that lead to an install: Server shows the host, the choice of KubeSolo, K3s or RKE2 and the host checks of that choice; Access asks for the address and DNS name of the API server and the node name; Review shows the release and the node name from the plan; Install shows the progress. The choices go into the configuration file, which keeps its other settings, and the install runs in a `zeatend-install-<id>.service` unit, as `zeatend apply` does, in the language of the screens. It goes on when the SSH session ends, and `sudo zeatend` opens the Install screen of a running install again.

The screens are in English, 繁體中文 or 简体中文 from the locale, and F2 changes the language. A terminal that cannot show Chinese gets English with ASCII borders. Without a terminal, `zeatend` says to run `zeatend plan` and `zeatend apply`.

#### `zeatend uninstall` removes the cluster from the host

`zeatend uninstall` runs `k3s-uninstall.sh`, `k3s-agent-uninstall.sh` or `rke2-uninstall.sh`, or on KubeSolo stops it and removes its service, binary, configuration and data directory, and then removes the files zeatend wrote: its state directories with the install record and downloads, the manifests, configuration files, join token and `sysctl` file. It shows what it removes and what stays and asks first; `--yes` skips the question. Volumes in the local-path storage of K3s and KubeSolo, `/var/lib/zeabur/storage` and `/var/lib/longhorn` stay unless `--delete-volumes` is given. A node that joined a cluster stays in the cluster's node list, and the output names the `kubectl delete node` to run on a server. On a clean host it says there is nothing to remove.

#### `apply` upgrades a cluster one minor version at a time

On an installed cluster, `zeatend apply` from a newer zeatend installs the release it pins, or the `version` you set, and restarts the service. Upgrade the servers first, one at a time, then the workers. `apply` stops before it changes anything when the release is older than the installed one, when a server would move Kubernetes more than one minor version, or when a worker would run a newer Kubernetes than its API server, as the Kubernetes version skew policy says. The message names the release to apply first.

### Fixes

#### The install screens start the install with the plan you reviewed

The Review screen keeps the plan it shows, with what it found on the host, and the install unit applies that plan. When the host changed after the Review screen, `apply --plan` changes nothing and says so, instead of the screens comparing the release and node name only.

#### `zeatend uninstall` removes the routes into the pod network

After the K3s or RKE2 uninstall script runs, `zeatend uninstall` deletes the routes into the pod network `10.42.0.0/16` that are left, such as a blackhole route for the node's block of pod addresses. A later install of any distribution on the same host can then reach its own pods.
