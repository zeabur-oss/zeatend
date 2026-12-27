---
default: patch
---

# Check node readiness and volume locations again on retry

On the first K3s or RKE2 server, `apply` checks that the node is Ready even when the service already runs. The readiness timeout also covers a stalled check.

Before stopping a node, `uninstall` checks both the original and temporary volume folders for mounts, lookup errors and conflicts left by an interrupted uninstall.
