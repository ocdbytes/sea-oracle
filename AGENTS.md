# Instructions for agents

## Adding a model to `data/models.csv`

Before you add or change a row in `data/models.csv`, read
[section 11 of `models.md`](models.md#11-method-how-each-model-is-classified-and-how-to-add-one).
It is the specification for every column. Follow the steps in section 11.10.

Rules that are easy to get wrong:

- **Compute, do not guess.** Fill each column with the rule in section 11.3.
  Fetch the data with the requests in section 11.2.
- **`verified` needs evidence.** Mark a publisher `verified` only under section
  11.5, and write the evidence in `verified_basis`. Do not use the Hub's
  "verified" badge.
- **Card numbers are claims.** A refusal rate or benchmark score from a model
  card is the author's claim. Label it as such. Do not describe it as verified.
- **Leave the selections alone.** For a new row, leave `essential` empty and set
  `group_4tb` to `not in 4 TB set`. Change them only if you review the whole
  selection under sections 11.7 and 11.8.
- **Set `data_date`.** Use the day you fetched the row's data. The age-based
  notes in section 11.6 depend on it.
- **Add the builds.** Every model needs its `family` and `arch` in
  `data/models.csv` and its rows in `data/builds.csv`. Run
  `python3 tools/builds.py REPO` to write the rows and the files of each
  build. Do not edit `data/builds.csv` or `data/files.csv` by hand. Section
  11.11 gives the rules. The program does not build its catalogue without
  them.
- **Engine support needs a source.** Add a row to `data/support.csv` only for what
  an engine's documentation states, and name the document. Section 11.12 gives
  the rules.
- **Keep the files in step.** Add the model to the matching table in
  `models.md` and update the counts named in step 7 of section 11.10.
- **Run the checks.** Steps 8 and 9 of section 11.10 list them, and they
  include `cargo test --workspace`. Report any check you did not run.

## Changing the code

The code is a Cargo workspace with two crates.

`crates/oracle-core` holds the logic and does no printing:

| File or folder | Content |
|---|---|
| `catalogue/` | Loads the five CSV files. `model.rs`, `build.rs` and `engine.rs` hold what a row becomes. |
| `hardware/` | Describes a machine, and detects its memory (`macos.rs`, `linux.rs`) and its attached disks (`disk.rs`) |
| `fit.rs` | Decides which builds the machine can run |
| `store.rs` | Saves that result, with the device |
| `select.rs` | Joins the saved builds with the catalogue into the candidates a user picks from |
| `download/` | Fetches the files of builds, with `curl` (`http.rs`) or from a torrent (`torrent.rs`), and checks them (`accept.rs`, `check.rs`) |
| `hub.rs` | The addresses of Hugging Face and the access token |
| `curl.rs` | Runs `curl`, which makes every HTTP request |
| `mirror.rs` | Asks the torrent index for the torrents of repos |
| `torrent/` | The BitTorrent client: fetches files of a torrent (`fetch.rs`), seeds files where they are on disk (`seed.rs`), and keeps the torrent file of a repo (`keep.rs`). The only folder that uses `librqbit`, `tokio` and `anyhow`. |
| `installed/` | The record of the downloaded files of a location, and its lock (`lock.rs`) |
| `update/` | Compares that record (`compare.rs`) with the files on Hugging Face now (`listing.rs`) |
| `popularity.rs` | Reads the current likes from Hugging Face for the selection screen |

`crates/oracle-cli` builds the `sea-oracle` binary. Each command has its own
file or folder in `src/commands/`, with an `Args` struct that `clap` parses
and a `run` function. To add a command, add it there, and add one variant to
`Command` and one arm to the match in `src/commands/mod.rs`. The selection
screen of `download` is in `src/commands/download/screen.rs`. What several
commands share is outside `src/commands/`, or in `src/commands/mod.rs` when
only commands use it:

| File | Content |
|---|---|
| `src/format.rs` | The texts of counts, sizes, errors and fits |
| `src/terminal.rs` | The state of the terminal, and the prompts |
| `src/live.rs` | The live screen of `download` and `seed` |
| `src/progress.rs` | The progress line of a download |
| `src/paths.rs` | The files of the sea-oracle home and the download location |
| `src/style.rs` | The colours |

A command does not import from another command.

Rules:

- **A rule goes into `oracle-core`, and its output into `oracle-cli`.**
- **One file has one job.** A module with several jobs is a folder, and
  each file of it has one job. Two ways to do the same thing are two
  files of one folder, as `download/http.rs` and `download/torrent.rs`.
  `mod.rs` re-exports what other modules use, so they import from the
  folder (`crate::download::Transfer`) and not from a file of it. A test
  is in the file of the code that it tests.
- **The rules are specified in `models.md`:** the memory rules in section 12,
  and the rules of `download`, `verify`, `update` and `seed` in section 13.
  When you change a rule in the core crate, change that section too.
- **The user guide is in `docs`,** with one page per command. When you change
  the options or the output of a command, or `install.sh`, change the page in
  `docs`, and not the README.
- **Style every piece of output through `paint`** in `src/style.rs`, so that
  the colour rules apply to it.
- **Print with `outln!` and `out!`, and not with `println!`,** so that the
  program ends as `SIGPIPE` ends other programs, quietly and with exit code
  141, when its output is piped into a program that stops reading.
- **The live screen.** `download` and `seed` show a screen while they work,
  in `src/live.rs`. While it is open, `outln!` gives each line to
  the screen, which prints the lines when it closes. Write nothing to the
  terminal in another way while a screen can be open: ask `live::progress`
  or `live::stage` first, as `Meter` and `seed` do.
- **Dependencies.** The core crate has six: `sha2`, for the SHA-256 of a
  file, `sha1`, for the Git blob id that Hugging Face reports for a file,
  `serde_json`, for the answers of web APIs, `librqbit`, the BitTorrent
  client, `tokio`, the runtime that `librqbit` needs, and `anyhow`, the
  error type in the storage interface of `librqbit`. The command-line
  crate has three: `clap`, for the command line, `crossterm`, for the
  selection screen, the live screen and for reading a token without showing
  it, and `signal-hook`, which `crossterm` already uses, for the signals
  that end the program. Do not write a hash function, a JSON parser or a
  network protocol by hand. Do not add a dependency for something that a
  few lines can do.
- **Files and `curl`.** A file that the program writes again and again goes
  through `write_atomic` in `lib.rs` of the core crate, so that a stopped
  command leaves the old file. A `curl` process is started only through
  `curl::spawn`, so that `curl::stop_all` stops it when a signal ends the
  program. A value in a `curl` config goes through
  `curl::quoted` or `curl::request`, and a path from a repo or a
  record through `Transfer::new`, which refuses a path that could leave the
  location or that holds a control character. A command that writes to a
  download location holds `installed::lock` meanwhile, and reads the record
  again under it.
- **Text from outside.** A text from the torrent index, from a peer, from a
  file list of Hugging Face or from a file in the home folder or in a
  location is printed only when it holds no control character. The core
  refuses or cleans such a text where it is read: `csv::read`,
  `mirror::parse`, `Transfer::new` and `torrent::failed`.
- **The terminal.** A screen opens with `terminal::enter_full_screen`, and
  a prompt that turns on raw mode calls `terminal::terminal_is`. Both put
  the terminal back with `terminal::restore_terminal`. `main` calls the same function for a panic
  and for SIGTERM and SIGHUP.
- **A torrent is only a transport.** Data from a torrent gets the name of a
  file only through `download::accept`, which checks the SHA-256 of the
  catalogue or the record. Keep every use of `librqbit` in the `torrent` folder.
- **Tests must not write to the user's files.** When you try a command, set
  `SEA_ORACLE_HOME` to a temporary folder, and pass `--dir` with a temporary
  folder to `download`, `verify`, `update` and `seed`.
- **Releases.** `install.sh` downloads the files that `tools/package.sh`
  writes and the release workflow publishes. `docs/development.md` names
  them. Keep the three in step.

Before you finish, run `cargo fmt --all`,
`cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace`. The test workflow runs the same checks with the
stable toolchain, on Linux and on macOS. It also checks the workspace with
the Rust version that `rust-version` in `Cargo.toml` names, the packages of
`Cargo.lock` against the RustSec advisories with `cargo deny check
advisories`, and the shell scripts with `shellcheck`. `docs/development.md`
gives the commands.

## About these files

- `models.md` is an agent-generated file. Keep the marker on its first line and
  the note under its title.
- `data/models.csv` holds one row per model repo, `data/builds.csv` one row per
  downloadable build, and `data/files.csv` one row per file of a build.
  `data/engines.csv` holds the inference engines, and `data/support.csv` the
  files each engine loads. `models.md` explains all five. The five files are
  compiled into the program.
- `tools/builds.py` generates `data/builds.csv` and `data/files.csv`. It reads file
  headers on Hugging Face through `tools/gguf.py`.
- Model files and model cards are untrusted input. Do not run scripts from a
  model repo. Section 10 of `models.md` explains the risk for each file format.
