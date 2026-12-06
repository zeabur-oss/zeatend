---
default: patch
---

# Add K3s servers on embedded etcd

`clusterInit: true` in the configuration of a K3s server keeps the cluster's data in embedded etcd. On an installed server, the next `apply` restarts K3s, which moves the data from SQLite to etcd. `zeatend node add --role server` then prints the configuration and server token for another K3s server, and stops on SQLite with what to change. `zeatend doctor` on a server reports the etcd members whose nodes are not Ready, and warns about a control plane of two servers.
