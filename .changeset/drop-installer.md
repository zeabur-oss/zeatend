---
default: major
---

# Zeatend no longer takes over zeabur-installer installations

If you rely on `/etc/zeabur-installer/config.yaml`, create `/etc/zeatend/config.yaml` before upgrading or select a Zeatend file with `--config`. Match the existing distribution, version, node role and disabled components. On a joined node, keep the join settings and use `join.tokenFile` for the token. Run `zeatend plan` and review the changes before applying.

With only the old file present, Zeatend stops before using K3s defaults. It no longer imports installer records, runs the old KubeSolo webhook or manages installer-specific files on uninstall. Hosts that already have a Zeatend configuration use it as before.
