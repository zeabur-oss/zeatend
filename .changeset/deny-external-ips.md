---
default: minor
---

# Refuse new externalIPs on Services

A Service with `externalIPs` can take traffic meant for another address. K3s and RKE2 servers now refuse new ones, through Kubernetes' own `DenyServiceExternalIPs`. Existing `externalIPs` keep working. Use an Ingress or a Service of type LoadBalancer instead.

On an existing server, run `apply` once to turn it on. The plan lists the change to `config.yaml`, and the service restarts.
