# sea-oracle documentation

This folder is the user guide. Each command has one page.

| Page | Content |
|---|---|
| [Install](install.md) | The requirements, the install command and how to remove the program |
| [`analyse`](analyse.md) | Which builds this machine runs, and how. Start here. |
| [`download`](download.md) | The selection screen, the options, gated repos and the token |
| [`verify`](verify.md) | Check the downloaded files again |
| [`update`](update.md) | Fetch the files that changed on Hugging Face |
| [Files on your machine](files.md) | What `sea-oracle` writes, and where |
| [Development](development.md) | The project layout, the checks and the workflows |

## The order of the commands

```text
analyse    finds the builds that this machine runs and saves the list
   |
download   fetches the builds you choose and records every file
   |
verify     checks the files against the record, at any later time
update     fetches the files that changed on Hugging Face, after you confirm
```

## Options of every command

| Option | Effect |
|---|---|
| `--color WHEN` | Colour the output: `auto`, `always` or `never`. `auto` colours on a terminal, unless `NO_COLOR` is set or `TERM` is `dumb`. |
| `--help` | Print the options of the command. |

## Other documents

- [`models.md`](../models.md) holds the model list and every rule that the
  tool applies, with sources. Section 12 has the memory rules. Section 13 has
  the rules of `download`, `verify` and `update`.
- [`CONTRIBUTING.md`](../CONTRIBUTING.md) explains how to add a model or an
  engine.
- [`AGENTS.md`](../AGENTS.md) gives the same instructions to coding agents.
