---
default: major
---

# Zeatend no longer installs KubeSolo

Zeatend now installs, upgrades, checks and removes K3s and RKE2 only. `distribution: kubesolo` is an error.

A KubeSolo cluster that Zeatend set up keeps running. To upgrade or uninstall it, use Zeatend 0.2.1. To set up a new KubeSolo cluster, use [KubeSolo's own installer](https://github.com/portainer/kubesolo).

K3s and RKE2 hosts need no change.
