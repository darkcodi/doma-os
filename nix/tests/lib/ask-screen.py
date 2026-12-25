"""ask-screen: sends the request from standard input to the desktop of whoever runs it, and prints the answer. See seen.nix."""

import os
import socket
import sys

with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as desktop:
    desktop.connect(f"/run/user/{os.getuid()}/doma-seen.sock")
    desktop.sendall(sys.stdin.buffer.read().strip() + b"\n")
    answer = desktop.makefile("rb").readline()
if not answer:
    sys.exit("The desktop has closed the connection.")
sys.stdout.buffer.write(answer)
