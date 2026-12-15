---
default: patch
---

# K3s servers and agents start at boot after an upgrade

An upgrade could leave a running service disabled. Run `zeatend apply` again to restore startup at boot without restarting an otherwise unchanged service. `zeatend doctor` now warns when the service is disabled.
