# Files on your machine

| Path | Content |
|---|---|
| `~/.local/bin/sea-oracle` | The program, put there by `install.sh` |
| `~/.sea-oracle/supported.csv` | The builds that run here and the device they were found for, written by `analyse` |
| `~/.sea-oracle/likes.csv` | The likes and download counts that `download` last fetched from Hugging Face |
| `~/.sea-oracle/last-location` | The location of your last download, as an absolute path, so that `download` can offer to continue it from any folder |
| `~/.sea-oracle/models/` | The default download location |
| `~/.sea-oracle/engines/` | Managed runtimes installed on request by `serve --install`. The `latest` channel keeps separate versioned installations under each engine directory; `.install.lock` serializes provisioning. |
| `~/.sea-oracle/serve-setup.lock` | Serializes approved harness edits. A preview does not create it. |
| `~/.sea-oracle/jobs/NAME/` | Private serving job definition and, on macOS, its manual service definition and bounded logs. [`serve job`](serve-jobs.md) describes the native login and service files. |
| `sea-oracle/models/` on an attached disk | The download location of `--disk` |
| `installed.csv` in a download location | The record of the files that `download` and `update` put there, each with its commit, size and SHA-256 |
| `.torrents/publisher/model/` in a download location | The data of a torrent of a repo that is not complete. `download` removes it when the files of the build are complete. |
| `download.pending` in a download location | The builds of a download that was started and is not complete. `download` removes it when every file is there, or when you choose not to continue. |
| `.lock` in a download location | An empty file that `download` and `update` lock while they write to the location, so that only one of them does. It stays there and can be deleted when no command runs. |
| `publisher/model.torrent` in a download location | The file list of the torrent of a repo, written by `download` and `seed`. `seed` reads it in place of an answer from the index and from peers. |
| A file ending in `.part` | Data that is not complete yet: a file that is being downloaded, or one of the files above while it is written. The file gets its name when it is complete, and the next run continues or replaces what a stopped command left. |

Set the environment variable `SEA_ORACLE_HOME` to use another folder than
`~/.sea-oracle`. A leading `~` is your home folder, and a relative path is
taken from the current folder, as for `--dir`.

The formats are specified in [`models.md`](../models.md#13-downloading):
`supported.csv` in section 13.1, `installed.csv` in section 13.5,
`likes.csv` in section 13.9 and the torrent file in section 13.11.

Remove each OS-supervised server with `serve job remove NAME` before
removing Oracle or its home, so no native service registration is left.

To remove the program and its data, delete the program, `~/.sea-oracle`
and every other download location that you used. To remove client settings
added by `serve local setup`, remove the standalone Claude settings file
or the named provider from Pi or OMP; the review names the paths.

[Back to the documentation index](README.md)
