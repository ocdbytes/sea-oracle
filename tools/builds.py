"""Regenerates data/builds.csv and data/files.csv from data/models.csv and the
files on Hugging Face.

Usage:
    python3 tools/builds.py            # every model in data/models.csv
    python3 tools/builds.py REPO ...   # only these repos; other rows are kept

For each repo the script lists the files, groups them into builds with the
rule of models.md 11.9, and measures the lookup table of every GGUF build
from the file headers (see tools/gguf.py). It records the commit of the repo
and the path, size and SHA-256 of every file of a build, so that a download
can be pinned to that commit and checked. models.md 11.11 specifies the
columns. The script needs `curl` and makes anonymous requests only. When a
request fails, the run stops and neither file is changed.
"""
import csv
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import quote

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gguf  # noqa: E402

DATA = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "data")
MODELS = os.path.join(DATA, "models.csv")
BUILDS = os.path.join(DATA, "builds.csv")
FILES = os.path.join(DATA, "files.csv")
FIELDS = ["model", "build_file", "format", "build_gib", "table_gib", "table_basis", "revision"]
FILE_FIELDS = ["model", "build_file", "path", "bytes", "sha256"]
GIB = 2**30
SHARD = re.compile(r"-\d{5}-of-\d{5}(?=\.gguf$)")
# llama.cpp reads this tensor from disk on demand when it is larger than 4 GiB.
TABLE_TENSOR = "per_layer_token_embd"
TABLE_MIN_BYTES = 4 * GIB


def files_of(repo):
    """Returns the files of a repo, its lower-case tags and its commit.

    Each file is a dict with name, size, hash and sha256. `hash` identifies
    the content and is always set. `sha256` is empty for a file that is not
    stored with Git LFS, because the Hub publishes no SHA-256 for it.
    """
    out = subprocess.run(
        ["curl", "-s", "-g", "-f", "-m", "60", f"https://huggingface.co/api/models/{repo}?blobs=true"],
        capture_output=True,
    )
    if out.returncode != 0:
        raise SystemExit(f"cannot list the files of {repo}")
    data = json.loads(out.stdout)
    if not data.get("sha"):
        raise SystemExit(f"the file list of {repo} names no commit")
    files = [
        {
            "name": s["rfilename"],
            "size": s.get("size") or 0,
            "hash": (s.get("lfs") or {}).get("sha256") or s.get("blobId"),
            "sha256": (s.get("lfs") or {}).get("sha256") or "",
        }
        for s in data.get("siblings", [])
    ]
    return files, " ".join(data.get("tags", [])).lower(), data["sha"]


def builds_of(files):
    """Returns {build name: files} by the grouping rule of models.md 11.9."""
    groups = {}
    for f in files:
        base = f["name"].split("/")[-1]
        if not base.endswith(".gguf"):
            continue
        if re.match(r"(mmproj|mtp)", base, re.I) or re.search(r"draft|patch|engram", base, re.I):
            continue
        groups.setdefault(SHARD.sub("", f["name"]), []).append(f)
    # The minimum is for a group and not for a file: the first shard of a
    # split build can hold only metadata and be a few MiB large.
    groups = {path: group for path, group in groups.items() if sum(f["size"] for f in group) >= 2 * GIB}
    if len(groups) <= 1:
        return {"whole repo": files}
    best = {}
    for path in sorted(groups, key=len):
        best.setdefault(path.split("/")[-1], groups[path])
    return best


def table_bytes(repo, revision, f, cache):
    """Returns the size of the lookup table in one GGUF file at a commit.

    Returns None when the Hub refuses access to the file with 401 or 403, or
    the file is not a valid GGUF file. Any other failure of a request raises
    gguf.FetchError.
    """
    if f["hash"] not in cache:
        url = f"https://huggingface.co/{repo}/resolve/{revision}/{quote(f['name'])}"
        try:
            _, tensors = gguf.read_header(url, f["size"])
            cache[f["hash"]] = sum(
                size for name, size in tensors if name.startswith(TABLE_TENSOR) and size > TABLE_MIN_BYTES
            )
        except gguf.GgufError:
            cache[f["hash"]] = None
    return cache[f["hash"]]


def measure(repo, revision, files, cache):
    """Returns the table size of a build in bytes, or None if a header is unreadable.

    Every GGUF file of the build is read, because each shard of a split build
    lists only its own tensors.
    """
    sizes = [
        table_bytes(repo, revision, f, cache)
        for f in files
        if f["name"].endswith(".gguf") and f["size"] >= 2**20
    ]
    return None if any(s is None for s in sizes) else sum(sizes)


def rows_of(repo, cache):
    """Returns the data/builds.csv rows of one repo, without the family fallback.

    Each row also carries the files of its build under the key `files`.
    """
    files, tags, revision = files_of(repo)
    builds = builds_of(files)
    has_gguf = any(f["name"].endswith(".gguf") for f in files)
    rows = []
    # The smallest build is read first. A repo holds one model, so when its
    # smallest build has no table, no other build has one either.
    order = sorted(builds, key=lambda name: sum(f["size"] for f in builds[name]))
    probe = measure(repo, revision, builds[order[0]], cache) if has_gguf else None
    for name in order:
        group = builds[name]
        gguf_build = any(f["name"].endswith(".gguf") for f in group)
        if gguf_build:
            fmt = "gguf"
        elif "exl3" in repo.lower() or "exl3" in tags:
            fmt = "exl3"
        elif any(f["name"].endswith(".safetensors") for f in group):
            fmt = "safetensors"
        else:
            fmt = "other"
        if not gguf_build:
            table, basis = 0, "not gguf"
        elif probe == 0:
            table, basis = 0, "no table in gguf header"
        else:
            table = probe if name == order[0] else measure(repo, revision, group, cache)
            basis = "gguf header" if table is not None else "header not readable"
        rows.append({
            "model": repo,
            "build_file": name,
            "format": fmt,
            "build_bytes": sum(f["size"] for f in group),
            "table_bytes": table,
            "table_basis": basis,
            "revision": revision,
            "files": group,
        })
    return rows


def main():
    models = list(csv.DictReader(open(MODELS, newline="")))
    family = {m["model"]: m["family"] for m in models}
    wanted = sys.argv[1:] or [m["model"] for m in models]
    unknown = [repo for repo in wanted if repo not in family]
    if unknown:
        raise SystemExit(f"not in data/models.csv: {', '.join(unknown)}")

    cache = {}
    try:
        with ThreadPoolExecutor(max_workers=8) as pool:
            fresh = [row for rows in pool.map(lambda repo: rows_of(repo, cache), wanted) for row in rows]
    except gguf.FetchError as error:
        raise SystemExit(f"{error}\nNothing was written. Run the command again.") from None

    kept, kept_files = [], []
    if sys.argv[1:] and os.path.exists(BUILDS):
        kept = [r for r in csv.DictReader(open(BUILDS, newline="")) if r["model"] not in wanted]
    if sys.argv[1:] and os.path.exists(FILES):
        kept_files = [r for r in csv.DictReader(open(FILES, newline="")) if r["model"] not in wanted]
    for repo in sorted({r["model"] for r in kept + kept_files} - set(family)):
        print(f"dropped the rows of {repo}, which is not in data/models.csv")
    kept = [r for r in kept if r["model"] in family]
    kept_files = [r for r in kept_files if r["model"] in family]

    # A header that cannot be read (a gated repo) takes the smallest table
    # measured in the same family. The real table is that size or larger.
    smallest = {}
    for row in fresh:
        if row["table_basis"] == "gguf header" and row["table_bytes"] > 0:
            fam = family[row["model"]]
            smallest[fam] = min(smallest.get(fam, row["table_bytes"]), row["table_bytes"])
    for row in kept:
        if row["table_basis"] == "gguf header" and float(row["table_gib"]) > 0:
            fam = family[row["model"]]
            size = float(row["table_gib"]) * GIB
            smallest[fam] = min(smallest.get(fam, size), size)
    out = list(kept)
    file_rows = list(kept_files)
    for row in fresh:
        for f in row["files"]:
            file_rows.append({
                "model": row["model"],
                "build_file": row["build_file"],
                "path": f["name"],
                "bytes": f["size"],
                "sha256": f["sha256"],
            })
        if row["table_basis"] == "header not readable":
            fam = family[row["model"]]
            row["table_bytes"] = smallest.get(fam, 0)
            if fam in smallest:
                row["table_basis"] = "assumed: smallest table measured in the family"
        out.append({
            "model": row["model"],
            "build_file": row["build_file"],
            "format": row["format"],
            "build_gib": round(row["build_bytes"] / GIB, 1),
            "table_gib": round(row["table_bytes"] / GIB, 1),
            "table_basis": row["table_basis"],
            "revision": row["revision"],
        })

    position = {m["model"]: i for i, m in enumerate(models)}
    out.sort(key=lambda r: (position[r["model"]], float(r["build_gib"])))
    order = {(r["model"], r["build_file"]): i for i, r in enumerate(out)}
    file_rows.sort(key=lambda r: (order[(r["model"], r["build_file"])], r["path"]))
    # Both files are written in full before either one is replaced, so that
    # an interrupt does not leave one new file beside one old file.
    written = ((BUILDS, FIELDS, out), (FILES, FILE_FIELDS, file_rows))
    for path, fields, rows in written:
        with open(path + ".part", "w", newline="") as fh:
            writer = csv.DictWriter(fh, fieldnames=fields)
            writer.writeheader()
            writer.writerows(rows)
    for path, _, _ in written:
        os.replace(path + ".part", path)
    counts = {}
    for row in out:
        counts[row["table_basis"]] = counts.get(row["table_basis"], 0) + 1
    print(f"{len(out)} builds of {len({r['model'] for r in out})} repos written to data/builds.csv")
    print(f"{len(file_rows)} files written to data/files.csv")
    for basis, count in sorted(counts.items(), key=lambda item: -item[1]):
        print(f"  {count:4d}  {basis}")


if __name__ == "__main__":
    main()
