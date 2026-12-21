# Development

## Project layout

```text
crates/oracle-core   The logic: catalogue, hardware and attached disks, fit rules,
                     saved list, selection, downloads, Hugging Face and curl,
                     record of downloads, updates, current likes, torrent
                     mirrors, the BitTorrent client, serving and harness setup
crates/oracle-cli    The `sea-oracle` binary, with one file or folder per command
                     in src/commands/; owns arguments, line output and command flow
crates/oracle-tui    Shared terminal presentation and lifecycle; interactive
                     Browse, Review, Transfer, Seed and Serve jobs. The CLI
                     decides how its commands stop.
data/                The catalogue: five CSV files
tools/               builds.py and gguf.py regenerate data/builds.csv and data/files.csv;
                     package.sh packs the program for a release
install.sh           Installs the `sea-oracle` command
.github/workflows/   The test workflow and the release workflow
models.md            The model list, the method and the rules, with sources
docs/                The user guide, with one page per command
```

## Checks

Run these before you finish a change:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 -B crates/oracle-core/src/serve/launch/test_mlx_server.py
```

Set `SEA_ORACLE_HOME` to a temporary folder when you try a command, and pass
`--dir` with a temporary folder to `download`, `verify`, `update` and `seed`,
so that a test does not write to your `~/.sea-oracle`. For
`serve local setup`, also use a temporary `HOME` and clear or set the
harness directory and profile overrides for the test.

The BitTorrent library compiles C code, so a build from source needs a C
compiler. The Python test checks the MLX HTTP transport without installing
MLX or running inference.

Three more checks run in CI. Run them when you change `Cargo.lock`, use a
newer feature of Rust, or change a script:

```sh
cargo +1.95 check --workspace --all-targets --locked   # the rust-version of Cargo.toml
cargo deny check advisories                             # RustSec advisories
shellcheck install.sh tools/package.sh
```

`deny.toml` lists the advisories that the check ignores, each with its
reason. Ignore an advisory only when it names no defect, or when you can
show that its defect cannot occur in this program.

One test of `torrent/seed.rs` starts two BitTorrent clients and connects them
over the loopback address of the machine. It uses no tracker and no other
network, and takes about four seconds.

## Where a change goes

- A rule goes into `crates/oracle-core`, and its output into
  `crates/oracle-cli`.
- The rules of `analyse` are specified in
  [section 12 of `models.md`](../models.md#12-running-a-model-that-is-larger-than-memory),
  and the rules of `download`, `verify`, `update`, `seed` and `serve` in
  [section 13](../models.md#13-downloading). Change the section together with
  the code.
- When you change the options or the output of a command, change its page in
  this folder too.
- [`CONTRIBUTING.md`](../CONTRIBUTING.md) explains how to add a model or an
  engine. [`AGENTS.md`](../AGENTS.md) gives the same instructions to coding
  agents.

## Workflows

Two workflows run on GitHub.

**Test** (`.github/workflows/test.yml`) runs on every push to `main` or
`master` and on every pull request. It has three jobs:

- `test` runs the three checks above on Linux and on macOS with the stable
  Rust of the runner, checks the scripts, installs the program from source
  and runs `sea-oracle analyse` once.
- `oldest-rust` checks the code with the `rust-version` of `Cargo.toml`.
- `advisories` runs `cargo deny check advisories`.

Both workflows pin each action to a full commit SHA, as
[GitHub recommends](https://docs.github.com/en/actions/reference/security/secure-use#using-third-party-actions),
with the version in a comment. To update an action, take the commit of the
new version tag from `git ls-remote https://github.com/actions/checkout`.

**Release** (`.github/workflows/release.yml`) runs when a version tag is
pushed. The tag must be the version in `Cargo.toml` with a `v` before it:

```sh
git tag v0.0.7
git push origin v0.0.7
```

The workflow runs the test workflow, builds the program for the four platforms
of [Install](install.md), and publishes a release with one archive per
platform, the SHA-256 file of each archive, and `install.sh`. When a job of
the test workflow or one build fails, nothing is published. A new advisory
therefore stops a release until an update removes it or `deny.toml` ignores
it.

To try the four builds before you push a tag, start the workflow by hand.
Such a run publishes nothing:

```sh
gh workflow run release.yml
```

| Target | Runner |
| --- | --- |
| `aarch64-apple-darwin` | `macos-latest` |
| `x86_64-apple-darwin` | `macos-latest`, which builds for the other processor |
| `x86_64-unknown-linux-musl` | `ubuntu-latest` |
| `aarch64-unknown-linux-musl` | `ubuntu-24.04-arm` |

`tools/package.sh` builds one archive. `install.sh` downloads the files by
their names, so the two scripts must name them alike:

```sh
rustup target add aarch64-apple-darwin
tools/package.sh aarch64-apple-darwin     # writes two files to dist/
```

| File | Content |
| --- | --- |
| `sea-oracle-TARGET.tar.gz` | An archive with the program `sea-oracle` at its top level |
| `sea-oracle-TARGET.tar.gz.sha256` | The output of `shasum -a 256` for the archive |

The Linux targets are the static ones, so that the program does not depend on
the C library of the system. Their build needs the C compiler for musl, which
the release workflow installs as the package `musl-tools`.

[Back to the documentation index](README.md)
