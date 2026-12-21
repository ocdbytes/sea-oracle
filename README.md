<h1 align="center">
  <img src="docs/assets/sea-oracle-banner.svg" width="420" alt="sea-oracle">
</h1>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#usage">Quick start</a> ·
  <a href="#terminal-screens">Terminal screens</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#torrents">Peer-to-peer</a> ·
  <a href="#documentation">Docs</a>
</p>

`sea-oracle` is a terminal tool for finding, downloading, verifying, and serving
open-weight models. It compares a curated catalogue with your machine's memory
to show which builds fit, which use RAM or SSD offload, and how much disk space
they take.

## Why sea-oracle

We support free speech and open inquiry. People should be able to choose the
models they run, keep local copies, and share them where the licence allows.
No single platform should decide which models everyone can access.

Local files and optional peer-to-peer distribution put more of that choice
in your hands. `sea-oracle` still uses a curated catalogue and upstream
services where needed; it is not an anonymous network or a replacement for
model licences.

## Install

Prebuilt binaries are available for **macOS** (Apple Silicon and Intel) and
**Linux** (x86-64 and ARM64). Windows is not supported.

```sh
curl -fsSL --connect-timeout 10 https://github.com/ocdbytes/sea-oracle/releases/latest/download/install.sh | sh
```

The [installer](install.sh) verifies the release archive against its published
SHA-256 and installs `sea-oracle` in `~/.local/bin`. It does not need Rust.
Download an archive directly from [Releases](https://github.com/ocdbytes/sea-oracle/releases/latest),
or run `./install.sh --source` from a clone to build this branch. Source builds
need Rust 1.95 or newer and a C compiler. See the [install guide](docs/install.md)
for requirements and removal.

## Usage

```sh
sea-oracle download                                # pick builds in the TUI
sea-oracle analyse                                 # optional: inspect the hardware fit estimates
sea-oracle --no-tui download --supported --dry-run  # print a plan without downloading
```

`download` detects your hardware if you haven't run `analyse`. In the picker,
press **Space** to select a build and **Enter** to review the plan. Downloads
resume after interruption. To use an external drive, pass `--disk NAME` or
`--dir PATH`.

Once you have a local model, serve it with a compatible engine. `--install`
explicitly opts in to installing the pinned engine in your `sea-oracle` home.

```sh
sea-oracle serve '/path/to/model.gguf' --install
```

Foreground serving uses loopback by default and stops with Ctrl-C. For named
servers that survive closing the terminal, see [Serve jobs](docs/serve-jobs.md).

## Terminal screens

**Browse** shows build variants and hardware fit before you select a download.

![Browse screen with a Gemma GGUF build selected and its memory fit shown.](docs/assets/sea-oracle-browse.png)

**Review** shows what will be fetched, where it will go, and whether torrents and peer uploads are enabled.

![Review screen showing the selected build, download size, destination, source, and sharing settings.](docs/assets/sea-oracle-review.png)

| Screen | What you control |
| --- | --- |
| **Browse → Review → Transfer** | Compare builds, change the destination or source, and follow progress and events. The result stays in your shell. |
| **Serve jobs** · `sea-oracle serve job` | See multiple model servers, their endpoints, readiness, and per-job logs. Closing the dashboard leaves the jobs running. |
| **Seed** · `sea-oracle seed` | See the files you're sharing, connected peers, and upload totals. Peer addresses stay hidden unless you reveal them. |

Screens open by default in an interactive terminal. Add `--no-tui` for
line-oriented prompts and output; explicit machine-readable commands such
as `sea-oracle serve job list --json` stay noninteractive.

## Commands

| Command | Purpose |
| --- | --- |
| [`analyse`](docs/analyse.md) | Estimate hardware fit and save a build list. |
| [`download`](docs/download.md) | Browse, review, and fetch builds with resumable transfers. |
| [`verify`](docs/verify.md) | Check installed files against their record and optionally repair them. |
| [`update`](docs/update.md) | Review upstream file changes before downloading replacements. |
| [`serve`](docs/serve.md) | Run a local GGUF or MLX-LM model with a supported engine. |
| [`serve job`](docs/serve-jobs.md) | Manage named servers through your OS user service manager. |
| [`seed`](docs/seed.md) | Share eligible installed files over BitTorrent. |

## Torrents

For eligible large files in non-gated MIT or Apache-2.0 model repos,
`download` can use torrents listed by [Pirate Face](https://pirateface.co),
an independent index. Hugging Face supplies files the torrent cannot deliver.
`sea-oracle` checks torrent data against the expected SHA-256 before accepting it.

- `--no-torrent` uses Hugging Face only. A dry run never asks the torrent index.
- `--no-seed` turns off uploads to peers during a torrent download. `seed` starts a separate sharing session.
- The index sees your IP address and the repos queried; peers and trackers see your IP when a torrent runs. Hiding addresses in the dashboard does not hide your address from the network.

See [torrent mirrors](docs/download.md#torrent-mirrors) and [seeding](docs/seed.md)
for the eligibility and privacy details.

## Safety

Treat model files as untrusted. A matching hash verifies the file's identity,
not its safety or the publisher's trustworthiness. Memory-fit estimates do
not predict speed. Downloading never starts inference; `serve` is a separate
command. Keep the engine up to date, don't run scripts from model repos
without reviewing them, and don't expose your model server publicly.

See [model file risks](models.md#10-can-a-model-file-compromise-a-system) and
the [serving guide](docs/serve.md) before loading new weights or allowing
access from another machine.

## Documentation

- [User guide](docs/README.md) — commands, configuration, and troubleshooting
- [Files on your machine](docs/files.md) — what the tool writes and where
- [Catalogue and methodology](models.md) — model entries, fit rules, and sources
- [Development](docs/development.md) and [Contributing](CONTRIBUTING.md) — build, check, and extend the project

## Licence

[MIT](LICENSE) for `sea-oracle`. Model weights remain subject to their own licences.
