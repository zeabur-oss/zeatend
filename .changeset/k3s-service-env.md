---
default: patch
---

# Warn before K3s overwrites service environment settings

`zeatend plan` warns when the K3s installer will replace a nonempty service environment file. Keep credentials for scheduled etcd snapshot uploads in a separate `EnvironmentFile` loaded by a systemd drop-in.
