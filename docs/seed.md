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

It seeds a file when the torrent holds it and the file passes the check of
the torrent. It reads your files where they are, and writes nothing to them.

```text
Location  ~/.sea-oracle/models
  mradermacher/Ornith-1.5-9B-uncensored-GGUF  1 file, 5.2 GiB, torrent file of the location

Checking the files against their torrents, then seeding until Ctrl-C. Peers and trackers see your address.
  seeding 1 torrent, 1 peer, 0 KiB uploaded
```

## The seed screen

On a terminal, the command shows a screen while it seeds: the logo, the
number of torrents that are seeded, the peers that are connected, the bytes
uploaded, and the lines above.

| Key | Effect |
|---|---|
| `q` or Ctrl-C | Stop seeding. |
| `d` | Detach: close the screen and go on seeding. The state is then shown on one line, as with `--plain`, and Ctrl-C stops the command. |

`--plain` shows no screen. There is also none when the output or the input
is not a terminal, when `TERM` is `dumb`, and in a window of less than 50
columns or 14 rows. To seed after
the terminal is closed, start the command in a tool such as `tmux` or with
`nohup`: detaching only closes the screen, and the command stays in the
terminal.

## What is seeded

- Only the large files of a build: those of 32 MiB or more, which have a
  SHA-256 from Hugging Face.
- Only repos with the licence Apache-2.0 or MIT, which allow redistribution.
- Never a gated repo.
- Only a file that the torrent of its repo holds, with the same path and
  size, and that passes the check of the torrent. A torrent with a file that
  does not match is not seeded, and the command says so when it ends.
- A repo without a torrent file in the location needs a peer online: the
  index gives a magnet link, so the file list comes from a peer. A torrent
  whose peers give no file list in 30 seconds is not seeded, and the command
  says so. A repo with a torrent file is seeded also when no other peer is
  online.

## Options

| Option | Effect |
|---|---|
| `--dir PATH` | Location of the downloads. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | The folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](download.md#an-attached-disk). |
| `--minutes N` | Stop after N minutes. Default: run until Ctrl-C. |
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
  the command says that the files on disk are not the files of the torrent,
  delete `publisher/model.torrent` to make the next start ask the index.

Section 13.11 of [`models.md`](../models.md#13-downloading) specifies the
torrent rules.

[Back to the documentation index](README.md)
