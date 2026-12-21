# `sea-oracle verify`

Checks the downloaded files again, at any later time. It compares every file
of the record `installed.csv` in the download location with its recorded size
and SHA-256. Without `--repair` it only reads: it does not change or remove a
file.

```text
Location  ~/.sea-oracle/models
Checking  1 build, 5 files, 1.2 GiB

nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr
  [1/5] .gitattributes  2 KiB  verified
  [2/5] README.md  16 KiB  missing
  [3/5] config.json  3 KiB  wrong size: 100 bytes, recorded 2182
  [4/5] hf_quant_config.json  6 KiB  verified
  [5/5] model.safetensors  1.2 GiB  verified

3 verified by SHA-256, 0 checked by size only, 2 failed.
```

## Results

| Result | Meaning |
|---|---|
| `verified` | The file has the recorded SHA-256. |
| `size only` | The file has the recorded size. The record has no SHA-256 for it, because its download did not finish. |
| `missing`, `wrong size`, `wrong SHA-256` | The file failed. Without repair, the command ends with exit code 1. |
| `cannot be read` | The file could not be read. The line gives the reason, and the other files are still checked. The command ends with exit code 1. |

The command also ends with exit code 1 when the location is not there, or is
a file. When another command writes to the location while files fail, it
says so: run `verify` again when that command ends.

## Repair

```sh
sea-oracle verify --repair --dir /path/to/models
```

Repair lists the missing files and files with a wrong size or SHA-256, then
asks before fetching them. It uses each file's recorded Hugging Face revision,
not the newest one. There is no need to delete a damaged file: it stays in
place until the replacement has passed its checks. The disk needs room to
stage the replacement alongside the old file.

If a failed file has no recorded SHA-256, repair fetches it from scratch,
checks its size, and records the SHA-256 of the new copy for future checks.
Files that pass by size alone are left alone. Repair also leaves unreadable
files alone; address the access or disk error shown for those files.

Use `--yes` in a script. The command exits with code 1 if you decline or
any failures remain. Gated repositories may need `--with-hf-token`.

## Options

| Option | Effect |
|---|---|
| `--dir PATH` | Location of the downloads. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | The folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](download.md#an-attached-disk). |
| `--repair` | Offer to fetch missing or damaged files at their recorded revisions. |
| `--yes` | Repair without asking for confirmation. Requires `--repair`. |
| `--with-hf-token` | Use `HF_TOKEN` or your Hugging Face login for gated repos. If neither is available, ask for the token. Requires `--repair`. |

## Notes

- **The recorded SHA-256.** For a large file it is the value that Hugging Face
  publishes. For a small file Hugging Face publishes none, and the record
  holds the SHA-256 that the file had when it was downloaded. The check then
  shows a later change of the file.
- **Time.** Hashing reads the whole file. On an Apple M4 Pro it ran at about
  2,400 MiB per second, which is about 6 seconds for a file of 14 GiB.
- **A location without a record.** A version before the record wrote none.
  Run the same `download` command again: it skips the files that are there
  and records them.

Sections 13.5 and 13.6 of [`models.md`](../models.md#13-downloading) specify the
record and the check.

[Back to the documentation index](README.md)
