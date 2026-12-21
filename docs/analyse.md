# `sea-oracle analyse`

Detects the memory and disk of the machine and lists the builds it can run, in
five groups:

| Group | Meaning |
|---|---|
| Runs natively | The whole build fits in memory. |
| Runs with the lookup table on disk | The engine reads the model's lookup table from the SSD. |
| Runs with experts or layers in system RAM | The GPU holds part of the build and RAM holds the rest. |
| Runs with experts streamed from the SSD | The engine reads expert weights from the SSD while it runs. |
| Does not run | The smallest build is too large, or no engine loads it here. |

```text
Machine   Apple M4 Pro
Memory    24.0 GiB shared by CPU and GPU, 16.0 GiB usable by a model
Reserved  8.0 GiB for the system, 2.0 GiB for the context
          Change these with --reserve and --context, each in GiB.
Disk      106.7 GiB free

Runs natively  18 models
The whole build fits in memory.

  * JonathanColetti/Qwen3.8-27B-Uncensored-GGUF  [llama.cpp]
        14.0 GiB file     14.0 GiB in memory  Qwen3.8-27B-Uncensored-noMTP-IQ4_XS.gguf

Saved the 24 builds that run here to ~/.sea-oracle/supported.csv.

Next step: download the models
  sea-oracle download               pick the builds on a screen
  sea-oracle download --essential   the essential models that run
  sea-oracle download --supported   every model that runs
```

The list is saved before the report is printed. When it cannot be saved, the
report is printed and the command then ends with exit code 1, because
`download` would use an older list.

`*` marks a model that the catalogue flags as essential. The names in brackets
are the engines whose documentation says they load that build. A model can be
in more than one group: with a smaller build that runs natively, and with a
larger build that needs a fix.

## The reserves

The `Reserved` line shows the memory that the command keeps back from a model.
The values are defaults, and an option replaces each of them. A smaller
reserve lets larger builds pass, and leaves less memory for the system and for
other programs.

## Options

| Option | Effect |
|---|---|
| `--ram GIB`, `--vram GIB`, `--free-disk GIB` | Replace a detected value. Use them to describe another machine. |
| `--shared` | CPU and GPU share one memory pool. This is the default on Apple Silicon. It cannot be combined with `--vram`, because shared memory has no separate GPU memory. |
| `--reserve GIB` | System memory left to the operating system. Default: 8 on shared memory, 6 otherwise. |
| `--gpu-reserve GIB` | GPU memory left to the driver and the desktop. Default: 1.5 for each card of up to 16 GiB, and 1 for each larger card. Not used on shared memory. |
| `--context GIB` | Memory kept for the context cache. Default: 2, which suits 32K tokens. |
| `--all` | Also list the models that do not run, with the reason. |

## Detection

The command detects the system memory on macOS and Linux. It detects
GPU memory for NVIDIA cards through `nvidia-smi`, and for AMD cards on Linux.
It adds up the memory of several cards, and leaves out an AMD card with
1.5 GiB or less, such as an integrated GPU with a small share of the RAM. For
another GPU, pass `--vram`.

A GPU whose memory is not above the GPU reserve has no usable memory. The
models then run on the CPU from system RAM, as on a machine without a GPU, and
the `Memory` line says so:

```text
Memory    32.0 GiB RAM, 26.0 GiB usable. The 0.5 GiB GPU has no usable memory: models run on the CPU
```

The `Disk` line is the free space of the disk that holds the folder you run
the command in. A build that is larger gets the note `not enough free disk`,
and is still saved to the list. [`download`](download.md) measures the
location that it downloads to, which can be another disk.

## The saved list

`analyse` saves the builds that run to `~/.sea-oracle/supported.csv`, with the
device they were found for. [`download`](download.md) uses that list when
present, or detects the machine with default settings when there is no list.
Run `analyse` for the full report or to save custom settings. A saved list
belongs to one version of the program: after upgrading `sea-oracle`, run
`analyse` again if a saved list from the previous version exists.

The rules that decide how a build fits are in
[section 12 of `models.md`](../models.md#12-running-a-model-that-is-larger-than-memory).

[Back to the documentation index](README.md)
