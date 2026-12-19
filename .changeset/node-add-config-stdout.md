---
default: minor
---

# `node add` prints only the join configuration on stdout

The configuration, with its join token, is the only thing on stdout, so a pipe can carry it from a cluster server to the new server without showing the token: `ssh <server> sudo zeatend node add | ssh <new-server> 'sudo sh -c "umask 077; mkdir -p /etc/zeatend; cat > /etc/zeatend/config.yaml"'`. The steps around it and the token's id go to stderr. The copy-and-paste heredoc is gone: write the file with the pipe, or with `node add > join.yaml` and `scp`.

An empty configuration file is now an error instead of the defaults, so a pipe from a failed `node add` cannot install a new cluster on the new server. Write `{}` for the defaults.
