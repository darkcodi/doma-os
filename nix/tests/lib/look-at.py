"""look-at [--short] FOLDER...: prints everything about the files in these folders as JSON, to compare it with another time
or place.

For each folder: a path below it, and what is there. `null` for a folder that doesn't exist. With `--short`, one checksum of
all that, without the times of folders: a folder that was put together again has the time at which that happened.
"""

import hashlib
import json
import os
import stat
import sys


def look(top: str) -> dict[str, dict[str, object]] | None:
    if not os.path.isdir(top):
        return None
    found: dict[str, dict[str, object]] = {}
    names: dict[int, list[str]] = {}
    for folder, folders, files in os.walk(top, onerror=lambda error: sys.exit(str(error))):
        for name in folders + files:
            path = os.path.join(folder, name)
            below = os.path.relpath(path, top)
            info = os.lstat(path)
            entry: dict[str, object] = {
                "mode": stat.filemode(info.st_mode),
                "owner": f"{info.st_uid}:{info.st_gid}",
                "changed": info.st_mtime_ns,
                "attributes": {
                    key: os.getxattr(path, key, follow_symlinks=False).hex()
                    for key in sorted(os.listxattr(path, follow_symlinks=False))
                },
            }
            if stat.S_ISREG(info.st_mode):
                with open(path, "rb") as file:
                    entry["content"] = hashlib.file_digest(file, "sha256").hexdigest()
                entry["size"] = info.st_size
                names.setdefault(info.st_ino, []).append(below)
            elif stat.S_ISLNK(info.st_mode):
                entry["content"] = os.readlink(path)
            found[below] = entry
    # Files with several names.
    for same in names.values():
        for name in same if len(same) > 1 else []:
            found[name]["names"] = sorted(same)
    return found


def short(found: dict[str, dict[str, object]] | None) -> str | None:
    if found is None:
        return None
    for entry in found.values():
        if str(entry["mode"]).startswith("d"):
            del entry["changed"]
    return hashlib.sha256(json.dumps(found, sort_keys=True).encode()).hexdigest()


folders = sys.argv[1:]
if folders[0] == "--short":
    json.dump({folder: short(look(folder)) for folder in folders[1:]}, sys.stdout)
else:
    json.dump({folder: look(folder) for folder in folders}, sys.stdout)
