# Add a worker to K3s or RKE2

Install the same version of zeatend on both machines (`zeatend guide install`, step 1).
Use the same provider and region. Allow TCP 10250 and UDP 8472 between nodes, and TCP
6443 to the server. RKE2 also needs TCP 9345 to the server and TCP 9099 between nodes. KubeSolo runs on one machine.

## Send the join configuration

From a computer with SSH access to both machines, replace `server` and `worker` with
their SSH addresses. Pipe the configuration straight to the new machine. It contains
a token, so never paste it into chat or run the first half on its own.

```sh
ssh server sudo zeatend node add | ssh worker sudo zeatend node join
```

The worker token lasts one hour. Keep the revocation command printed by the server.
If the worker cannot reach the server at its internal IP, use `node add --address`
with an address it can reach.

## Join the worker

On the worker, review the plan with the person who requested the change. Once they
approve, run `apply` and wait for Ready.

```sh
sudo zeatend plan
sudo zeatend apply
```

## Check that workloads can run

Back on the original server, revoke the worker token with the command you saved.
Then run this check with the node name from the plan in place of `worker-2`.

```sh
sudo zeatend doctor --node worker-2
```

Zeatend compares allocatable CPU and memory with the totals it saved at `node add`.
It schedules a temporary Pod on the worker and another on a different node, tests
traffic both ways and deletes the test namespace. Check one worker before adding the
next so the capacity comparison covers just that join.

## Adding another server

Use `node add --role server` in the pipe. Skip the worker check and never revoke
the server token. K3s needs embedded etcd for multiple servers. If it still uses
SQLite, back up the database, set `clusterInit: true` in the first server's
`/etc/zeatend/config.yaml` and run `sudo zeatend apply` there before adding a server.
