#!/usr/bin/env python3
"""Makes the first list of games from the last snapshot.tar, whose signature the
caller checked: what an umodm of plugin API `OLDEST` loads of it, which is the newest
version of each package, as no package has dependencies yet.

usage: first_list.py SNAPSHOT.TAR OLDEST OUT"""
import hashlib, lzma, sys, tarfile, tomllib
from datetime import datetime, timezone
from pathlib import Path

archive, oldest, out = sys.argv[1], sys.argv[2], Path(sys.argv[3])
with tarfile.open(archive) as tar:
    files = {member.name: tar.extractfile(member).read() for member in tar if member.isfile()}
index = tomllib.loads(files["index.toml"].decode())
number = lambda text: tuple(int(part) for part in text.split("."))

newest = {}
for entry in index["package"]:
    assert not entry.get("dependencies"), entry["id"]
    assert number(entry["api"])[0] == 1 and number(entry["api"]) <= (1, 61), entry
    best = newest.get(entry["id"])
    if best is None or number(entry["version"]) > number(best["version"]):
        newest[entry["id"]] = entry
kept = [entry for entry in index["package"] if newest[entry["id"]] is entry]

places, packages = {}, b""
for entry in kept:
    for path, digest in entry["files"].items():
        data = files[f"packages/{entry['id']}/{entry['version']}/{path}"]
        assert hashlib.sha256(data).hexdigest() == digest, path
        if digest in places:
            continue
        options = {"id": lzma.FILTER_LZMA2, "preset": 9 | lzma.PRESET_EXTREME,
                   "dict_size": max(4096, len(data))}
        packed = lzma.compress(data, lzma.FORMAT_XZ, lzma.CHECK_CRC64, filters=[options])
        places[digest] = [len(packages), len(packed)]
        packages += packed

serial = index["serial"] + 1
lines = [f"serial = {serial}", f"date = {datetime.now(timezone.utc):%Y-%m-%d}", f'oldest = "{oldest}"', ""]
for entry in kept:
    lines += ["[[package]]"] + [f'{key} = "{entry[key]}"' for key in ("id", "version", "api")]
    lines += ["", "[package.files]"]
    lines += [f'"{path}" = "{digest}"' for path, digest in sorted(entry["files"].items())] + [""]
lines += ["[packed]"] + [f"{digest} = {place}" for digest, place in sorted(places.items())]
out.mkdir(parents=True, exist_ok=True)
(out / "games.toml").write_text("\n".join(lines) + "\n")
(out / f"packages-{serial}.bin").write_bytes(packages)
print(f"list {serial}: {len(kept)} packages, {len(packages)} bytes")
