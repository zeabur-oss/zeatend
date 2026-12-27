---
default: patch
---

# Configuration errors no longer quote the file

An error in a configuration file names the line, the column and the cause, without an excerpt, so you can share it. Zeatend also passes proxy settings to the install unit in a file that only root can read.

The JSON plan excludes registry passwords from file digests for K3s, RKE2 and KubeSolo. `apply` reads the current password from the host.
