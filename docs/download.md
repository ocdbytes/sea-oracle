# `sea-oracle download`

Downloads builds: by BitTorrent when a torrent mirror holds the files, and
from Hugging Face otherwise. Run `sea-oracle download` to start: it detects
this machine if you haven't run [`analyse`](analyse.md). Use `analyse` for a
full report or to save custom memory settings.

## Browse and Review

On a terminal, `sea-oracle download` opens Browse unless you pass a preset
or resume a stopped download. It groups builds by whether they run on your
machine and whether they are essential. The build variant stays visible in
a narrow window. Details sit beside the list in a wide window; press `i` to
show or hide them, or to open them separately in a short window.

| Key | Effect |
|---|---|
| Space | Select or deselect the highlighted build. |
| `/`, `u`, `f` | Search repo and file names, cycle use case, or show only full memory fits. Filters never deselect builds. |
| `e`, `s`, `a` | Apply the essential, supported, or all preset to the shown builds only. |
| `n`, `z` | Clear all selections, or undo the last selection change. |
| `l`, `?` | Edit the destination, or show more shortcuts. |
| Enter | Review the selection, including builds hidden by filters. |

Review shows the estimated bytes left to fetch, total build size, free space,
and transfer source. The highlighted pick shows its full repo and build name
above the compact list, with the access link if it is gated. Enter starts
the transfer only if the destination can take the download.
Use Space to remove a build, `l` to change the folder, `t` to change the
source, `s` to change torrent uploads, or `h` to allow a Hugging Face token.
`--no-torrent` and `--no-seed` keep the corresponding options off. Esc
returns to Browse with the selection and cursor intact. `--yes` prints and
starts an unblocked plan without asking again; if Browse finds a blocker, you
can still change the folder or selection. `--dry-run` prints the plan and
reports any location blocker without starting the transfer.

Use `sea-oracle --no-tui download` for line-oriented input and output.
Enter a preset, `list` or `list <search>`, or select build numbers such as
`1,3-5`. If either stdin or stdout is not a terminal, use `--essential`,
`--supported`, or `--all` unless there is a stopped download to resume, and
pass `--yes` to write files. A `--dry-run` can show a preset or a stopped
download without `--yes`.

Browse starts with cached or built-in popularity counts. If the cache is
missing or at least an hour old, it refreshes them in the background from
Hugging Face without a token after the Browse list is shown. Starting a
transfer does not wait for the refresh. `--dry-run` reads only existing
numbers. Popularity never decides which files are downloaded or which SHA-256
is accepted.

## Options

| Option | Effect |
|---|---|
| `--essential` | Download the essential models that run. |
| `--supported` | Download every model that runs. |
| `--all` | Download every model of the catalogue, also those that do not run. |
| `--usecase WHAT` | `security`, `coding` or `all` (the default). |
| `--dir PATH` | Download location. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | Download to the folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](#an-attached-disk). |
| `--with-hf-token` | Send your Hugging Face token. Gated repos need it. |
| `--any-device` | Download also when the saved list was made for another device. |
| `--dry-run` | Show what would be downloaded and stop. It writes nothing, also not the note of a stopped download. The torrent index is not asked. It ends with exit code 1 when the download would stop for the location, as a download would. |
| `--yes` | Do not ask before the download starts. |
| `--no-torrent` | Fetch every file from Hugging Face, and use no torrent. |
| `--no-seed` | Do not upload to other peers while a torrent downloads. |
| `--plain` | Print lines, and show no screen while the files are fetched. |

## How a download behaves

- **Where.** Files go to `LOCATION/publisher/model/path`, at the commit that
  the catalogue recorded. Only [`update`](update.md) moves a file to a newer
  commit.
- **Check.** A file gets its name only when it has the size and the SHA-256
  of the catalogue. Data with another SHA-256 is removed and reported.
- **Stop and continue.** You can stop a download at any time. Run
  `sea-oracle download` again: it names the builds of the stopped download
  and asks `Review this download? [Y/n]`. A running download is not offered.
  Answer yes to see Review with those builds selected, then confirm to
  continue. `--no-tui` shows the same plan as text.
  Complete files are skipped and partial files continue, even if you ran
  `analyse` again. Answer no to the review offer to dismiss the stopped
  download; declining the final confirmation keeps it for next time.
  The last destination is remembered even if you haven't run `analyse`.
  Pass `--dir` or `--disk` when the download did not go to the default
  location or to the location of your last download. A build that
  this version's catalogue no longer has is left out, and the command says
  so.
- **Space.** The command stops before it fetches when the location has too
  little free space for what is still to fetch, or when it is on a FAT file
  system and a file has 4 GiB or more.
- **One at a time.** Only one `download`, `update` or `verify --repair` writes
  to a location.
- **Failures.** A failed file has its reason on its line, and the download
  goes on with the next file. A transfer without data for 120 seconds is
  stopped; the next run continues it.
- **Record.** The command writes `installed.csv` into the location.
  [`verify`](verify.md), `update` and `seed` read it.
- **Afterward.** A successful download shows each model's local file, first
  GGUF shard, or folder. When a named GGUF build fits in memory with llama.cpp
  at its assessed size, it also prints a `llama-cli` example with a
  2,048-token context. If an update changed the size, the old memory fit no
  longer decides whether to suggest an example. Install
  [llama.cpp](https://github.com/ggml-org/llama.cpp) separately. Other builds
  list compatible engines when known. `sea-oracle` never runs the model.
- **`curl`** does the transfers and must be version 7.75 or newer. It does
  not read `~/.curlrc`; a proxy comes from the environment, such as
  `https_proxy`.

With `--plain`, or after you detach from the screen, one line shows the
progress of the whole download, the speed and the time that is left:

```text
nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4
  [1-25/113] 25 small files  50.7 MiB
  25 downloaded and checked
  [26/113] model-00001-of-00088.safetensors  2.7 GiB
  224.9 MiB of 69.9 GiB  0%  28.7 MiB/s  about 41 min left
```

## The transfer screen

Transfer shows the current phase, build, overall byte progress, and the
latest events. Waiting for torrent peers, downloading, and checking a
file are separate phases; the byte bar finishing does not mean the files
have passed their checks yet.

| Key | Effect |
|---|---|
| `q` or Ctrl-C | Stop. Completed files stay and a partial file can continue on the next run. |
| `d` | Switch to plain output without stopping the download. |
| `v` | Open or close the scrollable event log. |

The screen closes automatically and prints the events and final result to
the shell. It is skipped with `--no-tui` or `--plain`, when stdin or stdout
is not a terminal, when `TERM` is `dumb`, or when the window is smaller than
50 columns by 14 rows. `--color never` and `NO_COLOR` turn colours off.

## An attached disk

`--disk NAME` downloads to the folder `sea-oracle/models` on the disk with
that name. `--disk` without a name uses the only attached disk. When several
disks are attached, it lists them and stops:

```text
$ sea-oracle download --essential --disk
error: 2 disks are attached; name one with --disk NAME
  T7      exfat     812.4 GiB free  /Volumes/T7
  Backup  apfs      120.0 GiB free  /Volumes/Backup
```

- **What counts as a disk.** A writable file system mounted below `/Volumes`
  on macOS, or below `/media`, `/run/media` or `/mnt` on Linux. Its name is
  the last part of that folder. For a network share or a read-only disk,
  give the folder with `--dir`.
- **FAT.** A FAT disk (`msdos` on macOS, `vfat` on Linux) cannot hold a file
  of 4 GiB or more, and most builds have such a file. exFAT, APFS, NTFS and
  ext4 have no such limit.
- **The other commands.** `verify`, `update` and `seed` take `--disk` in the
  same way. The record holds no path of this machine, so the disk can be
  used on another machine.

## Torrent mirrors

After you agreed to a download, the command asks a torrent index,
[pirateface.co](https://pirateface.co), for a torrent of each selected repo.
`--dry-run` does not ask it. A large file comes by torrent first when:

- the repo has the licence Apache-2.0 or MIT and is not gated;
- the index lists a torrent with a seeder for the repo, or for a copy of it
  under another owner;
- the torrent holds a file with the same path and size.

Every other file comes from Hugging Face. So does a file when no peer gives
the file list in 30 seconds, or the torrent delivers no data for 30 seconds.
A file from a torrent gets its name only when it has the SHA-256 of the
catalogue, exactly as a file from Hugging Face.

- **What others see.** The index learns your address and the repos you
  selected. Peers and the tracker of a torrent see your address.
- **Upload.** While a torrent downloads, the command also uploads to other
  peers. `--no-seed` turns that off. [`seed`](seed.md) shares after a
  download.
- **Speed.** A torrent is as fast as its peers. In the test, 5 to 8 seeders
  gave 1 to 10 MiB per second, and Hugging Face gave 32 MiB per second for
  the same file. `--no-torrent` uses Hugging Face only.
- **Unfinished data** of a torrent is kept in `.torrents` in the location,
  and the next run continues it.

## The device check

The saved list holds the builds that one device runs. `download` detects the
device it runs on and compares it with the device of the list: name, system,
memory sizes and memory layout. When they differ, it stops and tells you to
run `sea-oracle analyse` again. Pass `--any-device` when you made the list for
another machine on purpose, for example with
`sea-oracle analyse --ram 64 --vram 24`.

## Gated repos and the token

A gated repo is a repo whose publisher has turned on access requests. To get
its files, you must be logged in to Hugging Face and accept the publisher's
conditions on the repo page. That shares your username and email address with
the publisher, and some publishers approve each request by hand. Source:
[Hugging Face, "Gated models"](https://huggingface.co/docs/hub/models-gated).

Four repos of the catalogue are gated. For them you need the access on the
repo page and `--with-hf-token`. The text plan prints the link under each
gated repo, and a refused file names it again:

```text
    orcarouter/Qwen4-35B-A3B-abliterated-GGUF  gated
        28.8 GiB   Qwen4-35B-A3B-abliterated-Mix-31G.gguf, 1 file
                   request access: https://huggingface.co/orcarouter/Qwen4-35B-A3B-abliterated-GGUF
```

The token is sent only with `--with-hf-token`. The command takes it from
`HF_TOKEN` or from your Hugging Face login. If it finds neither, it asks for
it without showing what you type.

The rules of a download are in
[section 13 of `models.md`](../models.md#13-downloading).

[Back to the documentation index](README.md)
