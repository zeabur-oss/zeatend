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
