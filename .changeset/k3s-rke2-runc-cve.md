---
default: patch
---

# K3s and RKE2 clusters install a runc that fixes CVE-2026-119101

New K3s clusters install `v1.37.3+k3s1`, with runc v1.5.3, and new RKE2 clusters install `v1.37.3+rke2r1`, with runc v1.4.4. Both runc releases fix CVE-2026-119101, which let a malicious image use crafted symlinks to reach the host. A cluster that zeatend installed before keeps its version: upgrade it with the K3s or RKE2 upgrade steps.
