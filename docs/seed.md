# `sea-oracle seed`

Uploads downloaded builds to other peers by BitTorrent. `download` takes a
large file from a torrent when the torrent index lists one. This command
gives back: it seeds the files of a download location until you stop it.

It reads the record `installed.csv` of the location. For each recorded repo
it needs the torrent, which is the file list with a hash for each piece of
the data:

- **From the torrent file of the location.** `download` writes
  `publisher/model.torrent` beside the folder of a repo when a file of that
  repo came from a torrent. With this file, `seed` asks nobody: it sends no
  request to the index, and it does not wait for a peer.
- **From the index and peers.** For a repo without that file, `seed` asks
  the index for the magnet link and the peers of the torrent for the file
  list. When the files on disk pass the check, it writes the torrent file,
  so the next start needs neither.

It seeds the files of a torrent when the torrent holds them and all of them
pass the check of the torrent: one file that fails keeps the whole torrent
from being seeded. It reads your files where they are, and writes nothing to
them.

```text
Location  ~/.sea-oracle/models
  mradermacher/Ornith-1.5-9B-uncensored-GGUF  1 file, 5.2 GiB, torrent file of the location

Checking the files against their torrents, then seeding until Ctrl-C. Peers and trackers see your address.
  seeding 1 torrent, 1 peer, 0 KiB uploaded
```

## The seed screen

On a terminal, the Seed dashboard shows the session's seeded torrents,
peer connections and uploaded bytes. Select a torrent to see its checked
files and their sizes, its connected peers and its upload totals. The
panes sit side by side in a wide window and stack in a narrow one.
A connected peer is **Receiving** only if its uploaded byte counter grew
since the previous sample; otherwise it is **Idle**. Upload totals are
per torrent and per connection, not per file. Numeric peer addresses are
hidden by default and are never printed in plain output or replayed events.

| Key | Effect |
|---|---|
| `q` or Ctrl-C | Stop seeding. |
| `d` | Detach: close the screen and go on seeding. The state is then shown on one line, as with `--plain`, and Ctrl-C stops the command. |
| `Tab` / `Shift-Tab` | Focus the next / previous pane. |
| `↑` / `↓`, `Page Up` / `Page Down` | Select a torrent or scroll the focused list. |
| `a` | Show or hide numeric peer addresses. |
| `v` | Open or close the events view. Use the arrow or page keys to scroll. |

Stopping a session that has begun seeding ends the command with exit code 0,
even if it is still preparing other torrents. Stopping before seeding begins
ends with exit code 130, as `download` does.

There is no screen with the global `--no-tui` flag or with `--plain`. The
screen also needs terminal input and output, a terminal other than `dumb`,
and at least 50 columns and 14 rows when it opens. To seed after the
terminal is closed, start the command in `tmux` or with `nohup`.

## What is seeded

- The large files of a build: those of 32 MiB or more, which have a SHA-256
  from Hugging Face.
- Only repos with the licence Apache-2.0 or MIT, and never a gated repo.
- Only the files that the torrent of their repo holds, with the same path
  and size, when all of them pass the check of the torrent.
- Only a file of 32 MiB or more with a SHA-256, that is on disk.
- A repo without a torrent file in the location needs a peer online, which
  gives the file list. Without one in 30 seconds, the repo is not seeded.

The command says at its end which torrents were not seeded, and why.

## Options

| Option | Effect |
|---|---|
| `--dir PATH` | Location of the downloads. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | The folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](download.md#an-attached-disk). |
| `--minutes N` | Seed for up to N minutes after file lists and checks are complete. Zero checks without uploading. Default: seed each torrent as soon as it is ready, until Ctrl-C. |
| `--plain` | Print lines, and show no screen while the files are seeded. |

## Notes

- **What others see.** Peers and the trackers of a torrent see your address.
  The index learns your address and the names of the repos that have no
  torrent file in the location.
- **The first minutes.** Every start checks all the data that it will seed,
  which reads each file once.
- **Incoming connections.** The command opens a port for peers. Your system
  can ask whether `sea-oracle` may accept connections. Behind a router that
  forwards no port, it can still upload to the peers that it connects to.
- **Any file system.** The command needs no hard links and no copy of the
  files, so it also runs on an exFAT disk. With the torrent files in the
  location, a disk that moves to another machine can be seeded from there.
- **A torrent file that no longer fits.** `update` removes the torrent file
  of a repo when it replaces a large file of it. In any other case where
  the command says that a file on disk failed the check of the torrent, run
  `sea-oracle verify`: when every file passes it, delete
  `publisher/model.torrent` to make the next start ask the index.

Section 13.11 of [`models.md`](../models.md#13-downloading) specifies the
torrent rules.

[Back to the documentation index](README.md)
