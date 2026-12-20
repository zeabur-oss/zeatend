---
default: major
---

# K3s and RKE2 joins require a token with the cluster CA hash

Use the full `K10<ca-hash>::<credentials>` token in `join.token` or `join.tokenFile`. Zeatend rejects short tokens even when you run `plan` or `apply` again on a joined node. Running services keep their existing configuration.

For a new worker, run `zeatend node add` on a server. For another server, use `zeatend node add --role server`. On an existing worker, Zeatend also checks that the configured token matches the installed token. Changing only the configuration does not migrate a worker that joined with a short token.
