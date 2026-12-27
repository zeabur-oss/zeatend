---
default: patch
---

# Check node readiness and volume locations again on retry

On the first K3s or RKE2 server, `apply` checks that the node is Ready even when the service already runs. The readiness timeout also covers a stalled check.

Before stopping a node, `uninstall` checks both the original and temporary volume folders for mounts, lookup errors and conflicts left by an interrupted uninstall.

After an interrupted upgrade, Zeatend checks the installed binary's version. Run `apply` with that version to finish the upgrade and update the record. Zeatend extracts RKE2 again if its server or agent unit is missing.

A reviewed plan still applies after a planned removal has finished. Zeatend checks that the file is gone. Requests to update Canal have a ten-second timeout. Run `apply` again to finish the update.

When no distribution remains, `uninstall` names the shared paths it keeps. It recognizes KubeSolo's bridge network from its configuration. Before stopping KubeSolo it checks for mounts outside the runtime paths. It removes only routes that the network plugin made or whose interface is gone, and lists the routes it keeps.

On IPv6-only RKE2 nodes the join plan shows the `::1 localhost` entry to add. Help and the guides explain that Zeatend applies CIS hardening to K3s and RKE2 only.
