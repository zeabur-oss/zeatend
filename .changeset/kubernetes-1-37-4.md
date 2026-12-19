---
default: patch
---

# Kubernetes v1.37.4 on K3s and RKE2

New K3s clusters install `v1.37.4+k3s1` and new RKE2 clusters install `v1.37.4+rke2r1`, both with Kubernetes v1.37.4, which fixes CVE-2026-78663, CVE-2026-78661 and CVE-2026-97045 in golang.org/x/net and golang.org/x/text. KubeSolo hosts stay on `v1.3.2` with Kubernetes 1.36.6.
