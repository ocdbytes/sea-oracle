# `sea-oracle update`

Finds the files of your downloaded builds that changed on Hugging Face, and
fetches them after you confirm. `download` always fetches a file at the commit
that the catalogue recorded. This command is the only one that moves a file to
a newer commit.

It reads the record of the download location, asks Hugging Face for the
current files of each repo, and compares the hash of every file. A commit that
changes no file of a build is not an update for it.

```text
Location  ~/.sea-oracle/models
Checking  1 build of 1 repo on Hugging Face

nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr  whole repo
  changed: 3 files to fetch, 24 KiB; the build gets 6 KiB larger; the repo last changed on 2026-10-16
    changed  README.md  16 KiB, was 16 KiB
    changed  config.json  3 KiB, was 3 KiB
    removed  left-the-repo.json  no longer in the repo, the local copy stays
    new      hf_quant_config.json  6 KiB

1 changed, 0 up to date, 0 incomplete, 0 removed upstream, 0 not reachable.
To fetch: 3 files, 24 KiB.
Fetch these files and replace the old ones? [y/N] y
nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr
  [1/3] README.md  16 KiB
  done, Git blob id verified
  [2/3] config.json  3 KiB
  done, Git blob id verified
  [3/3] hf_quant_config.json  6 KiB
  done, Git blob id verified

3 fetched and checked, 0 failed.
```

## States

| State of a build | Meaning |
|---|---|
| `up to date` | Every file is the one on Hugging Face. |
| `changed` | A file has another content, or the publisher added a file to the build. |
| `incomplete` | A recorded file is not on disk with its recorded size, for example after a download that did not finish, also when the repo no longer holds it. Run the `download` command that the message names: it fetches the file at the commit of the record. |
| `removed upstream` | A file is no longer in the repo. The local copy stays. |
| `not reachable` | The files of the repo could not be listed, for example because the repo was removed. |

The command ends with exit code 1 when a file failed, a build was not
reachable or is incomplete, the location is not there or cannot take the new
files, or the token is refused. Without a terminal, pass `--yes`.

## How an update behaves

- **Replace.** A new file is fetched next to the old one, and takes its
  place only when it has the size and the hash that Hugging Face publishes:
  the SHA-256, or the Git blob id for a small file without one. An update
  that is interrupted leaves every file either old or new.
- **Space.** The command stops before it fetches when the location has no
  room for the new files, each fetched beside the file it replaces, or when
  it is on a FAT file system and a new file has 4 GiB or more.
- **One at a time.** Only one `download` or `update` writes to a location.
- **Fit.** When a changed build has another size, the memory rules of
  `analyse` are applied again, and the report says when it fits worse.
- **Edited files.** A small file that you edited counts as changed, and is
  fetched again.
- **Torrents.** A build that came by torrent is updated from Hugging Face
  like any other. When a large file is replaced, the torrent file of its
  repo is removed, because a torrent describes the files of one commit.
  [`seed`](seed.md) then asks the torrent index again.
- **Not an update.** A newer model in another repo comes with a new version
  of `sea-oracle`.
- **Safety.** An updated file is the one in the repo now, and not the one
  that the catalogue recorded. The hash check does not show that it is safe.

## Options

| Option | Effect |
|---|---|
| `--dir PATH` | Location of the downloads. Default: `~/.sea-oracle/models`. |
| `--disk [NAME]` | The folder `sea-oracle/models` on an attached disk, in place of `--dir`. See [An attached disk](download.md#an-attached-disk). |
| `--with-hf-token` | Send your Hugging Face token when files are fetched. Gated repos need it. |
| `--dry-run` | Show what changed and stop. It ends with exit code 1 when the update would stop for the location, as an update would. |
| `--yes` | Do not ask before the files are replaced. |

Section 13.7 of [`models.md`](../models.md#13-downloading) specifies each step.

[Back to the documentation index](README.md)
