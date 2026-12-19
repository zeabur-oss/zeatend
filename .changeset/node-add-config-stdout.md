---
default: minor
---

# `node add` prints only the join configuration on stdout, and `node join` receives it

The configuration, with its join token, is the only thing on stdout, so a pipe carries it from a cluster server to the new server without showing the token: `ssh <server> sudo zeatend node add | ssh <new-server> sudo zeatend node join`. The steps around it and the token's id go to stderr. The copy-and-paste heredoc is gone.

The new `node join` reads the configuration from stdin and writes it to the configuration file with mode 0600. It writes nothing unless it receives a join configuration, and it does not replace the configuration of an installed node.

An empty configuration file is now an error instead of the defaults. Write `{}` for the defaults.
