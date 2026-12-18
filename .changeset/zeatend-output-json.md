---
default: patch
---

# `--output json` for `plan`, `apply` and `doctor`, and JSON errors

`zeatend plan --json` and `zeatend apply --json` are now `--output json`, and `--json` is gone: change the scripts that use it. `zeatend doctor --output json` prints one report with its status, exit code and checks. With `--output json`, an error is one JSON object on stderr with `kind`, `detail` and `next`. Exit codes are now the same for every command: 2 when it failed or its command line is invalid, 3 when a download cannot be reached or `doctor` cannot run, and 4 when the person has to decide; they were 1 before.
