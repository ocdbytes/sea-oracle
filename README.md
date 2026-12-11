```text
          .--.
         (    )
          `--'
   O=======[]=======O
           ||
~~~~~~~~~~~||~~~~~~~~~~~
           ||
   _       ||       _
  / \      ||      / \
 /   \     ||     /   \
/_   _\    ||    /_   _\
  \  \     ||     /  /
   \  `.   ||   .'  /
    `.  `-.||.-'  .'
      `-.  \/  .-'
         `-..-'
```

# sea-oracle

**Find the open-weight models your machine can run, and download them.**

[![Test](https://github.com/ocdbytes/sea-oracle/actions/workflows/test.yml/badge.svg)](https://github.com/ocdbytes/sea-oracle/actions/workflows/test.yml)
[![Release](https://img.shields.io/github/v/release/ocdbytes/sea-oracle)](https://github.com/ocdbytes/sea-oracle/releases/latest)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue.svg)](LICENSE)

[Install](#install) ·
[Usage](#usage) ·
[Commands](#commands) ·
[Torrents](#torrents) ·
[Documentation](#documentation) ·
[Safety](#safety)

`sea-oracle` is a command-line tool for open-weight language models that are
used for coding and security research. It works from a catalogue of 93 model
repos with 575 downloadable builds, which is compiled into the program.

## Features

- **Fit.** Lists the builds that your machine can run, and how each one
  runs: natively, or with part of the model in system RAM or on the SSD.
- **Download.** Fetches the builds you choose into a folder or onto an
  attached disk, by BitTorrent when a torrent mirror holds them and from
  Hugging Face otherwise. A download that was stopped continues.
- **Verify.** Checks every file against the size and SHA-256 of its record,
  when it is fetched and again whenever you ask.
- **Update.** Fetches the files of a downloaded build again when the
  publisher changed them, after you confirm.
- **Seed.** Uploads downloaded builds to other peers by BitTorrent, when you
  start it for that.

## Install

On macOS or Linux:

```sh
curl -fsSL --connect-timeout 10 https://github.com/ocdbytes/sea-oracle/releases/latest/download/install.sh | sh
```

The command downloads the program of the latest release for your platform
into `~/.local/bin`. It needs no Rust toolchain and no clone of this
repository.

| Platform | Released binary |
| --- | --- |
| macOS on Apple Silicon | yes |
| macOS on Intel | yes |
| Linux on x86-64 | yes, static |
| Linux on ARM 64-bit | yes, static |
| Windows | not supported |

To build from source, clone the repository and run `./install.sh --source`.
That needs Rust 1.95 or newer and a C compiler. `download` and `update` need
`curl` 7.75 or newer. [Install](docs/install.md) has the details.

## Usage

```sh
sea-oracle analyse    # list the builds that this machine runs
sea-oracle download   # pick builds on a screen and fetch them
```

`analyse` detects the memory of the machine and groups the builds by how
they run:

```text
Machine   Apple M4 Pro
Memory    24.0 GiB shared by CPU and GPU, 16.0 GiB usable by a model
Reserved  8.0 GiB for the system, 2.0 GiB for the context
Disk      106.7 GiB free

Runs natively  18 models
The whole build fits in memory.

  * JonathanColetti/Qwen3.8-27B-Uncensored-GGUF  [llama.cpp]
        14.0 GiB file     14.0 GiB in memory  Qwen3.8-27B-Uncensored-noMTP-IQ4_XS.gguf

Saved the 24 builds that run here to ~/.sea-oracle/supported.csv.
```

`download` then offers these builds on a selection screen. It can also run
without a screen:

```sh
sea-oracle download --essential             # the essential models that run
sea-oracle download --supported --dry-run   # show the plan and stop
sea-oracle download --all --disk T7         # every model, onto an attached disk
```

## Commands

| Command | What it does |
| --- | --- |
| [`analyse`](docs/analyse.md) | Lists the builds that this machine runs, and saves them for `download` |
| [`download`](docs/download.md) | Fetches the builds you choose and checks each file |
| [`verify`](docs/verify.md) | Checks the downloaded files again |
| [`update`](docs/update.md) | Fetches the files that changed on Hugging Face |
| [`seed`](docs/seed.md) | Uploads the downloaded builds to other peers |

Every command has `--help`.

## Torrents

The torrents come from [Pirate Face](https://pirateface.co), a torrent index
for model repos. `sea-oracle` is an independent project and only asks the
index for torrents.

- `download` asks the index about each selected repo that has an Apache-2.0
  or MIT licence and is not gated, and uses a torrent that has a seeder.
  Every other file comes from Hugging Face.
- The index is asked only after you agreed to the download. `--dry-run`
  does not ask it, and `--no-torrent` uses Hugging Face only.
- A file from a torrent gets its name only when it has the SHA-256 of the
  catalogue, as a file from Hugging Face does.
- The index and the peers of a torrent see your address.
- `seed` uploads your downloaded builds to the peers of the same torrents.

[Torrent mirrors](docs/download.md#torrent-mirrors) and
[`seed`](docs/seed.md) have the details.

## Documentation

| Page | Content |
| --- | --- |
| [Install](docs/install.md) | The requirements, the install command and how to remove the program |
| [`analyse`](docs/analyse.md) | Which builds this machine runs, and how |
| [`download`](docs/download.md) | The selection screen, the options, attached disks, torrent mirrors, gated repos and the token |
| [`verify`](docs/verify.md) | Check the downloaded files again |
| [`update`](docs/update.md) | Fetch the files that changed on Hugging Face |
| [`seed`](docs/seed.md) | Upload downloaded builds to other peers by BitTorrent |
| [Files on your machine](docs/files.md) | What `sea-oracle` writes, and where |
| [Development](docs/development.md) | The project layout, the checks and the workflows |

[`models.md`](models.md) holds the model list and every rule that the tool
applies, with sources.

## Safety

A model file is untrusted input. Most builds in the catalogue come from
publishers that are not a known lab, and the catalogue marks them
`non-verified`. Read [section 10 of `models.md`](models.md#10-can-a-model-file-compromise-a-system)
before you load a downloaded file. In short:

- Keep your inference engine up to date.
- Do not run scripts from a model repo without reading them.
- Run a model from a non-verified publisher without credentials and without
  network access, above all when it controls tools.

`sea-oracle` only downloads and checks files. It does not load or run them. A
matching SHA-256 shows that a file is the one in the repo. It does not show
that the file is safe.

## Status

This is an early version.

- The memory figures are estimates from file sizes. The tool does not run a
  model and does not predict speed.
- It was run on macOS with Apple Silicon, and on Linux with a GPU and
  without one.

## Contributing

[`CONTRIBUTING.md`](CONTRIBUTING.md) explains how to add a model or an
engine, and [`AGENTS.md`](AGENTS.md) gives the same instructions to coding
agents. [Development](docs/development.md) lists the checks to run before a
pull request.

## Licence

MIT. See [`LICENSE`](LICENSE).
