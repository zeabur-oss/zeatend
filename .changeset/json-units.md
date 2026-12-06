---
default: patch
---

# Sizes in bytes and times in milliseconds in the plan JSON, and one telemetry switch

`zeatend plan --json` and the plan file that `zeatend apply --plan` reads now write every size in bytes and every time in milliseconds, with the unit in the field name: `memoryBytes`, `gomemlimitBytes`, `freeBytes`, `medianMs` and the like. A plan file written by an older zeatend no longer applies: run `zeatend plan --json` again. The `telemetry` key of the configuration file takes `on`, `off` or `debug`, the same values as `ZEATEND_TELEMETRY`; `true` and `false` still work as `on` and `off`.
