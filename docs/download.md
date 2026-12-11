# `sea-oracle download`

Downloads builds from Hugging Face. Run [`analyse`](analyse.md) first: it
saves the builds that this machine runs.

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
| `--with-hf-token` | Send your Hugging Face token. Gated repos need it. |
| `--any-device` | Download also when the saved list was made for another device. |
| `--dry-run` | Show what would be downloaded and stop. |
| `--yes` | Do not ask before the download starts. |

## How a download behaves

- Files go to `LOCATION/publisher/model/path`.
- A file is fetched at the commit that the catalogue recorded, so a later
  change of the repo does not change what you get. Only
  [`update`](update.md) moves a file to a newer commit.
- A file that is already complete is skipped, and a partial file is continued.
  You can interrupt a download and run the command again.
- A fetched file gets its name only when it has the size and the SHA-256 of
  the catalogue. Data with another SHA-256 is removed and reported, and the
  next run fetches the file again.
- The command stops before it starts when the location has too little space.
- The command writes the record `installed.csv` into the location.
  [`verify`](verify.md) and `update` read it.
- The small files of a build, those under 32 MiB, are fetched first and up to
  eight at the same time. Large files follow one after the other, each at the
  speed of your connection.

On a terminal, one line shows the progress of the whole download, the speed
and the time that is left:

```text
nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4
  [1-25/113] 25 small files  50.7 MiB
  25 downloaded and checked
  [26/113] model-00001-of-00088.safetensors  2.7 GiB
  224.9 MiB of 69.9 GiB  0%  28.7 MiB/s  about 41 min left
```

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
