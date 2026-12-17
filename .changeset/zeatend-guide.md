---
default: minor
---

# `zeatend guide` for agents, and no install screens without a terminal

`zeatend guide` lists the topics and rules, and `zeatend guide TOPIC` prints the steps to install, join, add a node, check, uninstall and read the output. The text is part of the binary, so it matches the version. `zeatend` with no command and no terminal on stdin and stderr now exits 4 and points to `zeatend guide`, where it printed another message and exited 2.
