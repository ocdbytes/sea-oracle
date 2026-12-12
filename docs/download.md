# `sea-oracle download`

Downloads builds: by BitTorrent when a torrent mirror holds the files, and
from Hugging Face otherwise. Run [`analyse`](analyse.md) first: it saves the
builds that this machine runs.

## The selection screen

Without `--essential`, `--supported` or `--all`, a screen opens. It lists
every build in three groups: the essential models that run, the other models
that run, and the models that do not run. You select builds, filter by use
case and change the download location. The lines under the list describe the
build under the cursor.

```text
 sea-oracle download  for Apple M4 Pro, 24.0 GiB shared by CPU and GPU
 Location  ~/.sea-oracle/models  106.7 GiB free
 Selected  4 builds, 63.8 GiB
 Use case  [all]  security   coding
 ──────────────────────────────────────────────────────────────────────────────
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
 Up/Down move   Space select   Enter download   q quit
 e essential   s supported   a all   n none   u use case   l location
```

A window of 100 columns or more also shows the file name of each build.

Before the screen opens, the command asks Hugging Face for the current likes
and download counts of the models, at most once an hour and without a token.
The credibility on the screen is computed from them. When Hugging Face does
not answer, the screen shows older numbers and names their source. These
numbers never decide which files are downloaded or which SHA-256 is accepted.

## Options

| Option | Effect |
|---|---|
| `--essential` | Download the essential models of the saved list. |
| `--supported` | Download every model of the saved list. |
| `--all` | Download every model of the catalogue, also those that do not run. |
| `--usecase WHAT` | `security`, `coding` or `all` (the default). |
| `--dir PATH` | Download location. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | Download to the folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](#an-attached-disk). |
| `--with-hf-token` | Send your Hugging Face token. Gated repos need it. |
| `--any-device` | Download also when the saved list was made for another device. |
| `--dry-run` | Show what would be downloaded and stop. The torrent index is not asked. |
| `--yes` | Do not ask before the download starts. |
| `--no-torrent` | Fetch every file from Hugging Face, and use no torrent. |
| `--no-seed` | Do not upload to other peers while a torrent downloads. |
| `--plain` | Print lines, and show no screen while the files are fetched. |

## How a download behaves

- Files go to `LOCATION/publisher/model/path`.
- A file is fetched at the commit that the catalogue recorded, so a later
  change of the repo does not change what you get. Only
  [`update`](update.md) moves a file to a newer commit.
- A file that is already complete is skipped, and a partial file is continued.
  You can interrupt a download and run the command again. A partial file
  that is larger than the file cannot be continued, so it is removed and the
  file is fetched from its start.
- A download that was stopped is offered again. When you run
  `sea-oracle download` without `--essential`, `--supported` or `--all`,
  the command first looks for a download that did not complete: in the
  location of `--dir` or `--disk`, and without these options also in the
  location of your last download. It names the builds and asks
  `Continue it? [Y/n]`. With yes, or with `--yes`, it continues these
  builds in that location and does not open the selection screen. With no,
  it does not offer that download again and opens the selection screen.
- A download that a version before 0.0.4 stopped is offered too. That
  version left no list of the selected builds, so the command offers the
  builds of the record that lack a file: these are the builds that had
  started. A build that you had selected and that had not started is not
  known. Select it again, and the files that are there are skipped. Name
  the location with `--dir` or `--disk` for this first run.
- The command stops before it starts when the location has too little free
  space. Data that an earlier run left counts as there, so a download that
  was stopped needs room for the rest only.
- Only one command writes to a location at a time. A second `download` or
  `update` on the same location stops with a message. It uses the file
  `.lock` of the location for this.
- A file that failed has its reason on its line, such as a full disk. When
  no data arrives for 120 seconds, the transfer is stopped and reported as
  failed, and the next run continues it.
- `curl` does the transfers, and must be version 7.75 or newer. The command
  does not read `~/.curlrc`. A proxy is taken from the environment
  variables that `curl` reads, such as `https_proxy`.
- A fetched file gets its name only when it has the size and the SHA-256 of
  the catalogue. Data with another SHA-256 is removed and reported, and the
  next run fetches the file again.
- The command stops before it starts when the location has too little space,
  or when it is on a FAT file system and a file of 4 GiB or more is still to
  fetch.
- The command writes the record `installed.csv` into the location.
  [`verify`](verify.md) and `update` read it.
- The small files of a build, those under 32 MiB, are fetched first and up to
  eight at the same time. Large files follow one after the other, each at the
  speed of your connection.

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

- When the screen closes, the lines of its lower part are printed to the
  terminal, so the record of the run stays there.
- `--plain` shows no screen. The command then prints its lines, and redraws
  one line with the progress.
- There is no screen when the output or the input is not a terminal, as in
  a script or a pipe, when `TERM` is `dumb`, and in a window of less than
  50 columns or 14 rows. A window of less
  than 72 columns or 22 rows has the screen without the logo.
- The logo has a blue gradient. `--color never` and `NO_COLOR` turn the
  colours off.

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

- **What counts as a disk.** A file system on a device that can be written
  and is mounted below `/Volumes` on macOS, or below `/media`, `/run/media`
  or `/mnt` on Linux. Its name is the last part of that folder, and the case
  of the letters is ignored. A second internal disk that is mounted there is
  listed too. A network share is not listed, and neither is a disk that is
  mounted read-only, as macOS mounts NTFS. For these, give the folder with
  `--dir`.
- **FAT.** A FAT disk cannot hold a file of 4 GiB or more, and most builds
  have such a file. The list names a FAT disk `msdos` on macOS and `vfat` on
  Linux. exFAT, APFS, NTFS and ext4 have no such limit. The check also
  applies to a folder given with `--dir`.
- **The other commands.** `verify`, `update` and `seed` take `--disk` in the
  same way. The record `installed.csv` holds no path of this machine, so the
  disk can be attached to another machine and used there.
- **Seeding.** [`seed`](seed.md) reads the files where they are, so it also
  works on a disk with exFAT.

## Torrent mirrors

When a download starts, the command asks a torrent index,
[pirateface.co](https://pirateface.co), for a torrent of each selected repo.
It says so under the plan and asks the index only after you agreed to the
download, with the question, with `--yes` or in the selection screen.
`--dry-run` does not ask the index.
A large file is fetched by torrent first when all of these hold:

- The repo has the licence Apache-2.0 or MIT, and is not gated.
- The index lists a torrent with a seeder for the repo, or for a copy of
  it: a repo with the same name under another owner. The line of the build
  names a copy.
- The torrent holds a file with the same path and size. The index gives a
  magnet link, so the file list of the torrent comes from its peers when the
  download starts.

After the index answered, a line marks a build with `by torrent` when the
first two hold. Every
other file comes from Hugging Face. So does a file when the torrent does not
hold it, when no peer gives the file list in 30 seconds, and when the
torrent delivers no data for 30 seconds.

A torrent is only a way to get the data. A file gets its name only when it
has the SHA-256 of the catalogue, exactly as a file from Hugging Face.

What you should know:

- **What others see.** The index learns your address and the repos you
  selected. Peers and the tracker of a torrent see your address.
- **Upload.** While a torrent downloads, the command also uploads its pieces
  to other peers. `--no-seed` turns that off. To keep sharing after a
  download, use [`seed`](seed.md).
- **The torrent file.** When a file from a torrent was accepted, the command
  writes the file list of that torrent to `publisher/model.torrent` in the
  location. `seed` reads it, and then needs neither the index nor a peer to
  start.
- **Speed.** A torrent is as fast as its peers, and it is not ended for
  being slow. In the test, a torrent with 5 to 8 seeders gave 1 to 10 MiB
  per second, and Hugging Face gave 32 MiB per second for the same file.
  `--no-torrent` uses Hugging Face only.
- **Unfinished data** of a torrent is kept in the folder `.torrents` of the
  location, in a folder for each repo, and the next run continues it, also
  with another torrent of the same repo. Data that a version before 0.0.4
  left in a folder named by the info-hash is moved there first.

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
