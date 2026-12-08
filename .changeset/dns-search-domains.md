---
default: patch
---

# The host checks warn about DNS search domains that answer names that do not exist

`plan`, `apply` and `doctor` look up a made-up name under each `search` domain of `/etc/resolv.conf`. When its DNS answers without NXDOMAIN, as if the name exists, they warn and name the domain: Pods try each search domain first, and the musl resolver of Alpine images and Zeabur Builder then can't find names such as `api.github.com`. Remove the domain from the host's resolver configuration.
