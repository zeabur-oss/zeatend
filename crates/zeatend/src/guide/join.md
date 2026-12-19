# Join a server to a cluster

A configuration file with a `join` section makes `plan` and `apply` join this server to an
existing K3s or RKE2 cluster, as a worker or as another server. You do not write it by hand:
`zeatend node add` on a server of the cluster prints it. See `zeatend guide add-node`.

Run on the new server, as root. Install zeatend first: see `zeatend guide install`, step 1.
The file holds a join token, so it must be mode 0600 and must not go into chat.

```sh
sudo zeatend plan
```

`plan` shows the release, the files it writes, the distance to the cluster server and which of
its ports this server reaches. A port shown as `CLOSED` is blocked between the two servers:
tell the person to open it. UDP ports show `unknown`, which is expected.

Read `preflight` in the JSON output. A failed check stops both commands. Report every failure and
its fix, and discard a failed plan. The inventory reflects the server when `node add` ran. Refresh
it before a new join if nodes or releases changed. If this machine is already joined, stop here
unless the person requested an upgrade. Never remove an existing installation automatically.

Show the person the plan and wait for a yes. Then:

```sh
sudo zeatend apply
```

`apply` installs the distribution, joins the cluster and waits until the node is `Ready`. To
apply the exact plan the person saw, save it with `zeatend plan --output json > plan.json` and run
`zeatend apply --plan plan.json`.

Keep `/etc/zeatend/config.yaml`: `apply` reads it again on an upgrade.
