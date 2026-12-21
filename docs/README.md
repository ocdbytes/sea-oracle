# sea-oracle documentation

This folder is the user guide. Each command has one page.

| Page | Content |
|---|---|
| [Install](install.md) | The requirements, the install command and how to remove the program |
| [`analyse`](analyse.md) | An optional hardware report and custom memory settings |
| [`download`](download.md) | The selection screen, the options, attached disks, torrent mirrors, gated repos and the token |
| [`verify`](verify.md) | Check downloaded files and optionally repair failures |
| [`update`](update.md) | Fetch the files that changed on Hugging Face |
| [`seed`](seed.md) | Upload downloaded builds to other peers by BitTorrent |
| [`serve`](serve.md) | Run a local inference server or configure client harnesses |
| [`serve job`](serve-jobs.md) | Manage model servers with the OS user service manager |
| [Files on your machine](files.md) | What `sea-oracle` writes, and where |
| [Development](development.md) | The project layout, the checks and the workflows |

## Getting started

Run `sea-oracle download` to choose a build for this machine. Use `analyse`
when you want a full report or need to set custom memory limits. After
downloading, use `verify` to check or repair files, `update` to fetch upstream
changes, or `seed` to share by BitTorrent. Use `serve` to run a downloaded
GGUF or MLX-LM model.

## Options of every command

| Option | Effect |
|---|---|
| `--color WHEN` | Colour the output, also the help and the errors of the command line: `auto`, `always` or `never`. `auto` colours on a terminal, unless `NO_COLOR` is set or `TERM` is `dumb`. |
| `--help` | Print the options of the command. |
| `--no-tui` | Use line-oriented input and output instead of full-screen views. `serve job` lists jobs. On a terminal, `download` uses a text picker unless you pass a preset or resume a stopped download. |

## Exit codes

| Code | Meaning |
|---|---|
| 0 | The command did its work, or found nothing to do. |
| 1 | The command failed, or found a problem: its last line says which. |
| 2 | The command line is not valid. |
| 130 | Ctrl-C stopped the command: at a prompt, on a screen or while it ran. `seed` ends with 0 when Ctrl-C ends a session that seeds, because that is how it ends. |
| 141 | The program that read the output stopped, as `head` does. The output was cut off, as for any program that `SIGPIPE` ends. |

## The download location

`download`, `verify`, `update` and `seed` work on one download location.
Give the same location to each of them.

| Option | Location |
|---|---|
| none | `~/.sea-oracle/models` |
| `--dir PATH` | The folder `PATH` |
| `--disk [NAME]` | The folder `sea-oracle/models` on an attached disk. Without `NAME`, the only attached disk. See [An attached disk](download.md#an-attached-disk). |

## Other documents

- [`models.md`](../models.md) holds the model list and every rule that the
  tool applies, with sources. Section 12 has the memory rules. Section 13 has
  the rules of `download`, `verify`, `update`, `seed` and `serve`.
- [`CONTRIBUTING.md`](../CONTRIBUTING.md) explains how to add a model or an
  engine.
- [`AGENTS.md`](../AGENTS.md) gives the same instructions to coding agents.
