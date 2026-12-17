# What the output looks like

Results go to stdout, progress and errors to stderr.

## plan

`zeatend plan` prints text for people. `zeatend plan --json` prints the plan as one JSON
document, without the host checks. Sizes are in bytes and times in milliseconds. Save it and
pass it to `zeatend apply --plan FILE`. A plan file from an older zeatend is refused: plan
again.

```sh
sudo zeatend plan --json > plan.json
```

## apply

`zeatend apply --json` prints JSON Lines on stdout, one object per line. The `event` field names
the kind: `step`, `note`, `line`, `download`, `download_end`, `done` and `failed`. The last
line is `done`, or `failed` with an `error`. Show `line` events to the person: they hold the
next commands.

```sh
sudo zeatend apply --json --plan plan.json
```

## Exit codes

| Command | Exit code |
| --- | --- |
| `plan`, `apply`, `node add`, `uninstall` | 0 success, 1 error. `apply` exits 130 when the follow stopped; the install goes on. |
| `doctor` | 0 ok, 1 warning, 2 failed, 3 cannot run. |
| `zeatend` with no command and no terminal | 4: it needs a person. Use `zeatend guide`. |
| `zeatend guide TOPIC` with an unknown topic | 2 |
