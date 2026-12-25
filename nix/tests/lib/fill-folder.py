"""fill-folder FOLDER LABEL: makes a folder with one of everything that a home folder can have in it.

The same label makes the same files.
"""

import os
import random
import sys

top, label = sys.argv[1:]
chance = random.Random(label)
# Long ago, so that a copy that forgets the time is found out.
long_ago = 1_500_000_000


def put(name: str, data: bytes, mode: int = 0o644) -> str:
    path = os.path.join(top, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as file:
        file.write(data)
    os.chmod(path, mode)
    os.utime(path, ns=(long_ago * 10**9, (long_ago + len(data)) * 10**9 + 123_456_789))
    return path


os.makedirs(top, exist_ok=True)
put("notes.txt", f"Notes from {label}\n".encode())
put("Projects/film/scene 1.raw", chance.randbytes(6_000_000))
put("Projects/film/Szene zwei, Köln – «final».raw", chance.randbytes(300_000))
put("Projects/empty", b"")
put("Projects/run", b"#!/bin/sh\necho hello\n", 0o755)
put(".secret", b"only for me\n", 0o600)
for number in range(300):
    put(f"many/{number // 50}/file {number}", chance.randbytes(chance.randrange(9000)))
os.makedirs(os.path.join(top, "nothing in it"), exist_ok=True)

os.link(put("Projects/one file", b"with two names\n"), os.path.join(top, "the same file"))
os.symlink("film/scene 1.raw", os.path.join(top, "Projects/a link"))
os.symlink("/nowhere/at/all", os.path.join(top, "a link to nothing"))

os.setxattr(put("tagged", b"red\n"), "user.color", label.encode())
# 8 MB to read, and next to nothing on the disk.
with open(os.path.join(top, "sparse"), "wb") as file:
    file.truncate(8_000_000)
    file.seek(5_000_000)
    file.write(label.encode())
put("read only/file", b"in a folder without the right to write\n", 0o444)
os.chmod(os.path.join(top, "read only"), 0o555)
