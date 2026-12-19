# Add a node to a cluster

Two servers take part: a server of the cluster, and the new server. Keep both in the same
provider and region. Between the nodes, allow TCP 10250 and UDP 8472, and TCP 6443 to the
servers. RKE2 also needs TCP 9345. KubeSolo takes no other node.

## 1. Send the join configuration

Install zeatend of the same version on the new server first: see step 2. Then run this pipe on
the person's computer, which reaches both servers over SSH:

```sh
ssh admin@10.0.1.10 sudo zeatend node add | ssh admin@10.0.1.11 sudo zeatend node join
```

`node add` runs on the cluster server. It writes the join configuration, which holds the join
token, to stdout. On the new server, `node join` checks that it is a join configuration and
writes it to `/etc/zeatend/config.yaml` with mode 0600; if `node add` fails, it writes nothing.
Never run `node add`
without the pipe, and never print the file: the token must not reach your output. On stderr it
prints the steps and the token's id, which is not secret.

Add `--role server` for another server instead of a worker. The new server reaches this one at
its `InternalIP`; to use another address, add `--address`. A worker's token lasts one hour; add
`--ttl` to change it, from `1m` to `24h`.

A K3s server can join only a cluster on etcd. If `node add --role server` stops and says the
data is in SQLite, add `clusterInit: true` to `/etc/zeatend/config.yaml` on the first server,
back up the data, and run `sudo zeatend apply`.

## 2. On the new server

Install zeatend of the same version: see `zeatend guide install`, step 1. Replace the first
line with `version=v` and the number that `zeatend --version` prints on the cluster server,
such as `version=v0.1.8`. After step 1, run `zeatend plan` and `zeatend apply` there, as root.
See `zeatend guide join`.

## 3. Back on the cluster server

Run the two commands that `node add` printed last on stderr. The first lists the nodes: the new one
must show `Ready`. The second revokes the worker's token.

Check the cluster:

```sh
sudo zeatend doctor
```
