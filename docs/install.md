# Install

## Requirements

- `curl`. The install command uses it. `download` and `update` need version
  7.75 or newer.
- To build from source: Rust 1.95 or newer and a C compiler. `cargo` refuses
  to build with an older version. The test workflow tests the code with the
  current stable version and checks that Rust 1.95 compiles it.
- To regenerate the catalogue files: Python 3.

## With one command

On macOS and on Linux:

```sh
curl -fsSL --connect-timeout 10 https://github.com/ocdbytes/sea-oracle/releases/latest/download/install.sh | sh
```

The command runs the install script of the latest release. The script
downloads the program for your platform and compares it with the SHA-256 that
the release states. It needs no Rust toolchain and no clone of the repository.

`--connect-timeout 10` keeps the command short on a network where one address
of GitHub's file host does not answer. Without it, `curl` can wait a minute
for that address before it tries the next one. The script sets the same limit
for its own downloads.

| Platform | Release file |
|---|---|
| macOS on Apple Silicon | `sea-oracle-aarch64-apple-darwin.tar.gz` |
| macOS on Intel | `sea-oracle-x86_64-apple-darwin.tar.gz` |
| Linux on x86-64 | `sea-oracle-x86_64-unknown-linux-musl.tar.gz` |
| Linux on ARM 64-bit | `sea-oracle-aarch64-unknown-linux-musl.tar.gz` |

On another platform the script stops. On macOS or Linux with another
processor, build from source. Windows is not supported.

## From a clone

```sh
./install.sh            # the released program, or a build from source when there is none
./install.sh --source   # always build from this folder
```

Use `--source` after you change the code. To run the program without an
install, use `cargo run -- analyse`.

## What the script does

1. It gets the program: from the latest release of
   [`ocdbytes/sea-oracle`](https://github.com/ocdbytes/sea-oracle) when the
   release has a file for your platform, and from a build with `cargo`
   otherwise.
2. It puts the program into `~/.local/bin` as `sea-oracle`. Set
   `SEA_ORACLE_BIN_DIR` to use another folder.
3. If the folder is not on your `PATH`, it prints the line that adds it:
   `export PATH="$HOME/.local/bin:$PATH"`. Put that line into the start file
   of your shell, for example `~/.zshrc`. The script changes no file of your
   shell.

## Check and remove

```sh
sea-oracle --version          # check the install
rm ~/.local/bin/sea-oracle    # remove the program
```

[Files on your machine](files.md) lists what the program itself writes.

[Back to the documentation index](README.md)
