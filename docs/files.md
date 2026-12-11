# Files on your machine

| Path | Content |
|---|---|
| `~/.local/bin/sea-oracle` | The program, put there by `install.sh` |
| `~/.sea-oracle/supported.csv` | The builds that run here and the device they were found for, written by `analyse` |
| `~/.sea-oracle/likes.csv` | The likes and download counts that `download` last fetched from Hugging Face |
| `~/.sea-oracle/models/` | The default download location |
| `installed.csv` in a download location | The record of the files that `download` and `update` put there, each with its commit, size and SHA-256 |

Set the environment variable `SEA_ORACLE_HOME` to use another folder than
`~/.sea-oracle`.

The formats are specified in [`models.md`](../models.md#13-downloading):
`supported.csv` in section 13.1, `installed.csv` in section 13.5 and
`likes.csv` in section 13.9.

To remove everything, delete the program, `~/.sea-oracle` and every other
download location that you used.

[Back to the documentation index](README.md)
