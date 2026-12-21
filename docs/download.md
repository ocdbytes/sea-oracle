# `sea-oracle download`

Downloads builds: by BitTorrent when a torrent mirror holds the files, and
from Hugging Face otherwise. Run `sea-oracle download` to start: it detects
this machine if you haven't run [`analyse`](analyse.md). Use `analyse` for a
full report or to save custom memory settings.

## The selection screen

Without `--essential`, `--supported` or `--all`, a screen opens. It lists
every build in three groups: the essential models that run, the other models
that run, and the models that do not run. The selection starts empty. The lines
under the list describe the build under the cursor.

```text
 sea-oracle download  for Apple M4 Pro, 24.0 GiB shared by CPU and GPU
 Location  ~/.sea-oracle/models  106.7 GiB free
 Selected  4 builds, 63.8 GiB
 Use case  [all]  security   coding   f fits in memory: off
 Search    no filter
       MODEL                                            SIZE  HOW IT RUNS
 Essential models that run  4 of 4 selected
 > [x] JonathanColetti/Qwen3.8-27B-Uncensored-G…    14.0 GiB  runs natively
   [x] AtomicChat/Inkling-2-Mini-Uncensored-GGUF    14.0 GiB  runs natively
   [x] peculiar-ragdoll/Cyber-Tiel-Coder-35B-A3…    13.1 GiB  runs natively
   [x] AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF     22.6 GiB  table on disk
 Other models that run  0 of 20 selected
   [ ] HauhauCS/Qwen3.6-35B-A3B-Uncensored-Hauh…    14.0 GiB  runs natively
 ── JonathanColetti/Qwen3.8-27B-Uncensored-GGUF ────────────── build 1 of 93 ──
 File   Qwen3.8-27B-Uncensored-noMTP-IQ4_XS.gguf · gguf · 1 file · 14.0 GiB
 Runs   natively · 14.0 GiB in memory · with llama.cpp
 Model  essential · uncensored · 2109 likes (fetched just now)
 Trust  credibility high · publisher not verified
 ──────────────────────────────────────────────────────────────────────────────
 Up/Down move  Space toggle build  Enter review  / search  q quit
 Shown: e essential  s supported  a all  │ n clear all  u case  l folder
```

A window of 100 columns or more also shows the file name of each build.

- Press `/` to search repo and file names, ignoring case. Enter keeps the
  search; Esc cancels your edits. Submit an empty search to clear it.
- Press `f` to show only builds that fit fully in memory (`runs natively`).
  Filters keep your selections; `Selected` counts those that are hidden.
- Press Space to toggle one build. The `e`, `s` and `a` presets apply to shown
  builds only; `n` clears the whole selection.
- Press Enter to review the selected builds, estimated remaining bytes,
  destination, gated repos and how the transfer uses BitTorrent. The
  transfer starts only after you confirm (or pass `--yes`). Declining goes
  back to the picker with the selection intact. If the disk cannot hold
  the selection, the picker shows why; deselect builds or press `l` to
  change the destination.

The picker starts with cached or built-in popularity counts. If the cache is
missing or at least an hour old, the picker refreshes it in the background
from Hugging Face without a token. `--dry-run` reads only existing numbers.
Popularity never decides which files are downloaded or which SHA-256 is accepted.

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
  Answer yes to see the plan, then confirm to continue without the picker.
  Complete files are skipped and partial files continue, even if you ran
  `analyse` again. Answer no to the review offer to dismiss the stopped
  download; declining the final confirmation keeps it for next time.
  Pass `--dir` or `--disk` when the download did not go to the
  default location or to the location of your last download. A build that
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
- **Afterward.** A successful download shows each model's local file or
  folder. When a named GGUF build fits in memory with llama.cpp, it also
  prints a `llama-cli` example with a 2,048-token context. Install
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

## The download screen

On a terminal, the command shows a screen while it fetches the files: the
logo, the build that is being fetched, the progress of the whole download,
and the lines that the command prints.

```text
           .--.
          (    )            sea-oracle download
           `--'             for Apple M4 Pro, 24.0 GiB shared by CPU and GPU
    O=======[]=======O      Location  ~/.sea-oracle/models
            ||
 ~~~~~~~~~~~||~~~~~~~~~~~   Build 1 of 4
            ||              nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr
    _       ||       _      whole repo
   / \      ||      / \
  /   \     ||     /   \    ████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░  20%
 /_   _\    ||    /_   _\   259.9 MiB of 1.2 GiB  20%  31.0 MiB/s  about 1 min left
   \  \     ||     /  /
    \  `.   ||   .'  /
     `.  `-.||.-'  .'
       `-.  \/  .-'
          `-..-'
 ──────────────────────────────────────────────────────────────────────────────
 nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr
   [1-4/5] 4 small files  25 KiB
   4 downloaded and checked
   [5/5] model.safetensors  1.2 GiB
 ──────────────────────────────────────────────────────────────────────────────
 q stop   d detach   Run the same command again to continue a download that was stopped.
```

| Key | Effect |
|---|---|
| `q` or Ctrl-C | Stop the download. The files that are complete stay, a partial file is continued by the next run. |
| `d` | Detach: close the screen and let the download go on. Its lines are printed to the terminal from then on, as with `--plain`, and Ctrl-C stops it. |

- When the screen closes, its lines are printed to the terminal.
- There is no screen with `--plain`, when the output or the input is not a
  terminal, when `TERM` is `dumb`, and in a window of less than 50 columns
  or 14 rows.
- `--color never` and `NO_COLOR` turn the colours off.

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
repo page and `--with-hf-token`. The download plan prints the link to the repo
page under each gated repo, and a refused file names it again:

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
