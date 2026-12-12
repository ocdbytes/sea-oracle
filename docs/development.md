# Development

## Project layout

```text
crates/oracle-core   The logic: catalogue, hardware and attached disks, fit rules,
                     saved list, downloads, record of downloads, updates, current
                     likes, torrent mirrors, the BitTorrent client
crates/oracle-cli    The `sea-oracle` binary, with one file or folder per command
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
```

Set `SEA_ORACLE_HOME` to a temporary folder when you try a command, and pass
`--dir` with a temporary folder to `download`, `verify`, `update` and `seed`,
so that a test does not write to your `~/.sea-oracle`.

The BitTorrent library compiles C code, so a build from source needs a C
compiler.

`Cargo.toml` declares Rust 1.95 as the `rust-version`. It is the oldest
version that `cargo` accepts for the workspace, because four packages of
`Cargo.lock` (`parking_lot`, `parking_lot_core`, `lock_api` and
`leaky-bucket`) declare it. Check with it when you change `Cargo.lock` or
use a newer feature of Rust:

```sh
rustup toolchain install 1.95 --profile minimal
cargo +1.95 check --workspace --all-targets --locked
```

When you change `Cargo.lock`, also check its packages against the
[RustSec advisories](https://rustsec.org):

```sh
cargo install --locked cargo-deny@0.22.3
cargo deny check advisories
```

`deny.toml` lists the advisories that the check ignores, each with its
reason. Ignore an advisory only when it names no defect, or when you can
show that its defect cannot occur in this program.

Run `shellcheck install.sh tools/package.sh` when you change a script.

One test of `torrent.rs` starts two BitTorrent clients and connects them
over the loopback address of the machine. It uses no tracker and no other
network, and takes about four seconds.

## Where a change goes

- A rule goes into `crates/oracle-core`, and its output into
  `crates/oracle-cli`.
- The rules of `analyse` are specified in
  [section 12 of `models.md`](../models.md#12-running-a-model-that-is-larger-than-memory),
  and the rules of `download`, `verify`, `update` and `seed` in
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

- `test` runs on Linux and on macOS. It runs the three checks above with the
  stable Rust toolchain of the runner, and `sh -n` on the two scripts. On
  Linux it also runs `shellcheck` on them. It then installs the program with
  `./install.sh --source` and runs `sea-oracle analyse` once.
- `oldest-rust` installs the `rust-version` of `Cargo.toml` and runs
  `cargo check --workspace --all-targets --locked` with it.
- `advisories` runs `cargo deny check advisories`. It fails when a package of
  `Cargo.lock` has an advisory that `deny.toml` does not ignore.

Both workflows pin each action to a full commit SHA, as
[GitHub recommends](https://docs.github.com/en/actions/reference/security/secure-use#using-third-party-actions),
with the version in a comment. To update an action, take the commit of the
new version tag from `git ls-remote https://github.com/actions/checkout`.

**Release** (`.github/workflows/release.yml`) runs when a version tag is
pushed. The tag must be the version in `Cargo.toml` with a `v` before it:

```sh
git tag v0.0.4
git push origin v0.0.4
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
