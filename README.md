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

`sea-oracle` is a command-line tool for open-weight language models that are
used for coding and security research. It does five things:

1. It lists the model builds that your machine can run, and how each one runs.
2. It downloads the builds you choose, into a folder or onto an attached
   disk: by BitTorrent when a torrent mirror holds them, and from Hugging
   Face otherwise.
3. It checks the downloaded files against the size and SHA-256 in its record.
4. It fetches the files of a downloaded build again when the publisher
   changed them, after you confirm.
5. It uploads downloaded builds to other peers by BitTorrent, when you start
   it for that.

It works from a catalogue of 93 model repos with 575 downloadable builds. The
catalogue is in the `data` folder and is compiled into the program.

## Quick start

Install the command on macOS or Linux:

```sh
curl -fsSL https://github.com/ocdbytes/sea-oracle/releases/latest/download/install.sh | sh
```

The command downloads the program of the latest release for your platform. It
needs no Rust toolchain and no clone of this repository.

```sh
sea-oracle analyse    # list the builds that this machine runs
sea-oracle download   # pick builds on a screen and fetch them
sea-oracle verify     # check the downloaded files again
sea-oracle update     # fetch the files that changed on Hugging Face
sea-oracle seed       # upload the downloaded builds to other peers
```

## Torrents

The torrents come from [Pirate Face](https://pirateface.co), a torrent index
for model repos. `sea-oracle` is an independent project and only asks the
index for torrents.

- `download` asks the index about each selected repo that has an Apache-2.0
  or MIT licence and is not gated, and uses a torrent that has a seeder.
  Every other file comes from Hugging Face.
- A file from a torrent gets its name only when it has the SHA-256 of the
  catalogue, as a file from Hugging Face does.
- The index and the peers of a torrent see your address. `--no-torrent` uses
  Hugging Face only.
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
applies, with sources. [`CONTRIBUTING.md`](CONTRIBUTING.md) explains how to add
a model or an engine, and [`AGENTS.md`](AGENTS.md) gives the same instructions
to coding agents.

## Status

This is an early version.

- The memory figures are estimates from file sizes. The tool does not run a
  model and does not predict speed.
- It was run on macOS with Apple Silicon, and on Linux without a GPU. The
  detection of NVIDIA and AMD GPUs on Linux follows their documentation and
  was not run. Windows is not supported.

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

## Licence

MIT. See [`LICENSE`](LICENSE).
