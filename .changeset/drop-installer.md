---
default: major
---

# Zeatend no longer takes over zeabur-installer installations

If you rely on `/etc/zeabur-installer/config.yaml`, you can upgrade to Zeatend v0.1.8 first and run `zeatend plan` to review the plan with the old settings. This command does not create a new configuration file.

Before upgrading to v0.2.0, create `/etc/zeatend/config.yaml` or select a Zeatend file with `--config`. Match the existing distribution, version, node role and disabled components. On a joined node, keep the join settings and use `join.tokenFile` for the token. After upgrading, run `zeatend plan` and review the changes before applying.

With only the old file present, Zeatend stops before using K3s defaults. It no longer imports installer records, runs the old KubeSolo webhook or manages installer-specific files on uninstall. Hosts that already have a Zeatend configuration use it as before.
