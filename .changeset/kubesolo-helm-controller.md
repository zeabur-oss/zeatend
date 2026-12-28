---
default: patch
---

# Charts install on KubeSolo

On KubeSolo, helm-controller can now install Helm charts, so Zeabur OSS can install its components there. KubeSolo's admission webhook changed every new Job, and helm-controller suspended its install Job each time. The KubeSolo unit now takes Jobs out of the webhook after each start.

Run `sudo zeatend apply` again on a KubeSolo host you already have. It restarts KubeSolo once.
