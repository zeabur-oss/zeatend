# Add a node to a cluster

Two servers take part: a server of the cluster, and the new server. Keep both in the same
provider and region. Between the nodes, allow TCP 10250 and UDP 8472, and TCP 6443 to the
servers. RKE2 also needs TCP 9345. KubeSolo takes no other node.

## 1. On a server of the cluster

```sh
sudo zeatend node add
```

It prints a configuration file with a join token, and the commands to run on the new server.
Add `--role server` for another server instead of a worker. The new server reaches this one at
its `InternalIP`; to use another address, add `--address`. A worker's token lasts one hour; add
`--ttl` to change it, from `1m` to `24h`.

The output holds a join token, which is a secret. Do not print it into chat or a ticket. Copy
it from one server to the other without showing it to the person, or give the person the
output and ask them to run it.

A K3s server can join only a cluster on etcd. If `node add --role server` stops and says the
data is in SQLite, add `clusterInit: true` to `/etc/zeatend/config.yaml` on the first server,
back up the data, and run `sudo zeatend apply`.

## 2. On the new server

Install zeatend of the same version: see `zeatend guide install`, step 1. Replace the first
line with `version=v` and the number that `zeatend --version` prints on the cluster server,
such as `version=v0.1.8`. Then run the commands
that `node add` printed, as root. See `zeatend guide join`.

## 3. Back on the cluster server

Run the two commands that `node add` printed last. The first lists the nodes: the new one
must show `Ready`. The second revokes the worker's token.

Check the cluster:

```sh
sudo zeatend doctor
```
