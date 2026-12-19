---
default: minor
---

# Check a host before it joins a cluster

`zeatend plan --output json` now includes a `preflight` list with each check, its status and a suggested fix. A blocker returns a failed exit status. Generate a fresh configuration with `zeatend node add` to include the cluster release, node identities and etcd status.

Run `zeatend doctor --node NAME` on the server after a worker joins. It reports the change in allocatable CPU and memory, schedules two temporary Pods on separate nodes, tests traffic both ways and removes the test namespace.
