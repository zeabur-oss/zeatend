---
default: major
---

# Zeatend no longer installs KubeSolo

Zeatend now installs, upgrades, checks and removes K3s and RKE2 only. `distribution: kubesolo` is an error.

A KubeSolo cluster that Zeatend set up keeps running. To upgrade or uninstall it, use Zeatend 0.2.1. To set up a new KubeSolo cluster, use [KubeSolo's own installer](https://github.com/portainer/kubesolo).

K3s and RKE2 hosts need no manual step. On Ubuntu 26.04 and other hosts where Zeatend installed an AppArmor profile, the next `apply` updates the profile and restarts K3s or RKE2 once.
