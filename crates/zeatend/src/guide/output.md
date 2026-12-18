# What the output looks like

Results go to stdout, progress and errors to stderr. Add `--output json` to any command to get
JSON; the default is `text`.

## plan

`zeatend plan` prints text for people. `zeatend plan --output json` prints the plan as one JSON
document, without the host checks. Sizes are in bytes and times in milliseconds. Save it and
pass it to `zeatend apply --plan FILE`. A plan file from an older zeatend is refused: plan
again.

```sh
sudo zeatend plan --output json > plan.json
```

## apply

`zeatend apply --output json` prints JSON Lines on stdout, one object per line. The `event` field
names the kind: `step`, `note`, `line`, `download`, `download_end`, `done` and `failed`. The last
line is `done`, or `failed` with an `error`. Show `line` events to the person: they hold the
next commands.

```sh
sudo zeatend apply --output json --plan plan.json
```

## doctor

`zeatend doctor --output json` prints one report: `status` (`pass`, `warn` or `fail`),
`exitCode` and `checks`. Each check has a `name`, a `status` and a `message` in English that
names what to do.

```sh
sudo zeatend doctor --output json
```

## Errors

With `--output json`, an error is one JSON object on stderr: `kind`, `detail` and `next`, the
commands to run next. `next` never holds a secret or a join token. The exit code follows the
kind.

| Exit code | Meaning | `kind` |
| --- | --- | --- |
| 0 | Success. | |
| 1 | `doctor` found a warning. | |
| 2 | The command failed, or its command line is invalid. | `failed`, `invalid_command_line` |
| 3 | A download cannot be reached, or `doctor` cannot run its checks. | `unreachable`, `cannot_check` |
| 4 | The person has to decide: a missing value, `uninstall` without `--yes` and without a terminal, or `zeatend` alone without a terminal. | `needs_input` |

`apply` exits 130 when the follow stopped; the install goes on. An unknown `guide` topic exits 2.
