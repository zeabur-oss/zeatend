# Check a server and its cluster

```sh
sudo zeatend doctor
```

It runs the host checks, then checks the service, the API server, the install record, the nodes,
the memory the kubelet keeps for the system and, on K3s and RKE2, that Secrets are stored
encrypted. Each line that is not `ok` names the command to run. With `--output json` it prints one report;
`zeatend guide output` describes it.

| Exit code | Meaning |
| --- | --- |
| 0 | Every check passed. |
| 1 | A check warned. |
| 2 | A check failed. |
| 3 | The checks could not run, such as without root. |

Tell the person every warning and failure, and what the line says to do.

## Verify one worker

On the K3s or RKE2 server that issued the join configuration, run:

```sh
sudo zeatend doctor --node worker-2
```

This runs only the worker test. It waits up to five minutes for Ready and checks
for a cordon or a blocking taint. It schedules two temporary BusyBox Pods on
different nodes, checks each can reach the other by Pod IP and removes their
namespace even when a check fails. If cleanup fails, the report names the namespace.

A capacity warning means the server could not compare the current nodes with
the last worker configuration it issued. The network test still runs.
