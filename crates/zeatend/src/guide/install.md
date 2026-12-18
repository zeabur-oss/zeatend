# Install a cluster on a server

Run every command on the server, as root, over SSH. Show the person the plan and wait for a
yes before you run `apply`.

## 1. Get zeatend on the server

Skip this when `zeatend --version` works on the server. The server needs systemd, x86-64 or
ARM64, root access, and access to github.com. The first line gets the latest version. To use a
given version, set `version=v0.2.0` instead.

```sh
version=$(basename "$(curl -fsSLo /dev/null -w '%{url_effective}' https://github.com/zeabur-oss/zeatend/releases/latest)")
arch=$(uname -m | sed 's/x86_64/amd64/; s/aarch64/arm64/')
curl -fsSLO "https://github.com/zeabur-oss/zeatend/releases/download/$version/zeatend-$version-linux-$arch.tar.gz" &&
  curl -fsSLO "https://github.com/zeabur-oss/zeatend/releases/download/$version/SHA256SUMS" &&
  sha256sum --ignore-missing -c SHA256SUMS &&
  tar -xzf "zeatend-$version-linux-$arch.tar.gz" zeatend &&
  sudo install -m 0755 zeatend /usr/local/bin/zeatend
zeatend --version
```

`sha256sum` must print `OK`. If the server reaches GitHub only through a proxy, stop and ask
the person.

## 2. Choose the distribution

Ask the person which one, unless they said. K3s is the default.

| Distribution | Use it for |
| --- | --- |
| `k3s` | One server, and workers or more servers later. 1900 MiB memory or more. |
| `rke2` | Three or more servers. |
| `kubesolo` | One small server that never takes another node. 1400 MiB memory or more. |

KubeSolo does not isolate projects from each other. Do not choose it when projects must stay
apart.

For K3s, skip the file: zeatend reads `/etc/zeatend/config.yaml` and uses K3s without it. For
the others, write it:

```sh
sudo mkdir -p /etc/zeatend
echo 'distribution: rke2' | sudo tee /etc/zeatend/config.yaml
```

Use `kubesolo` in place of `rke2` for KubeSolo.

## 3. Plan, review, apply

`plan` changes nothing. Save it, and show the person what it prints.

```sh
sudo zeatend plan
sudo zeatend plan --output json > plan.json
```

A `FAIL` line stops the install: fix what it names and plan again. A `warn` line does not stop
it; tell the person.

After the person says yes, apply exactly the plan they saw. `apply` refuses when the host
changed since the plan.

```sh
sudo zeatend apply --plan plan.json
```

The install runs in the systemd unit `zeatend-install-<id>.service` and goes on if SSH drops.
Run the same `apply` again to follow it. See `zeatend guide output` for exit codes and JSON.

## 4. Check

```sh
sudo zeatend doctor
```

See `zeatend guide check`. The result also prints how to use the cluster from the person's own
computer. The kubeconfig it names is a cluster admin credential: keep it on the server or the
person's computer, never in chat.
