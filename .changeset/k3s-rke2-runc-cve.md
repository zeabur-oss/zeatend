---
default: patch
---

# K3s, RKE2 and KubeSolo clusters install releases with security fixes

New K3s clusters install `v1.37.3+k3s1`, with runc v1.5.3, and new RKE2 clusters install `v1.37.3+rke2r1`, with runc v1.4.4. Both runc releases fix CVE-2026-119101, which let a malicious image use crafted symlinks to reach the host. New KubeSolo clusters install `v1.3.2`, which rebuilds KubeSolo with Go 1.26.11 and Alpine 3.23 to fix the CVEs in `v1.3.1`; it still installs Kubernetes 1.36.6. A cluster that zeatend installed before keeps its version: upgrade it with the upgrade steps of its distribution.
