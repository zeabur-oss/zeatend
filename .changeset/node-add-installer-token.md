---
default: patch
---

# `node add` keeps the installer's join token off stderr

When the installer stored a join token inline, the Longhorn instructions now describe how to create the configuration privately instead of printing it.
