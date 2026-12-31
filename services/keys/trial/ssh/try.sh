#!/usr/bin/env bash
# try.sh PROGRAMS WORK: as `services/keys/trial/try.sh`, for `ssh` and Git. PROGRAMS/bin also has doma-key-look, and the example `put` of this
# crate under the name doma.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
programs=$(realpath "$1")
mkdir -p "$2/out" "$2/tmp"
cd "$2"
nix build --impure -f "$here/machine.nix" --argstr programs "$programs" -o vm
rm -f disk.qcow2 out/said empty*.qcow2
SHARED_DIR=$PWD/out NIX_DISK_IMAGE=$PWD/disk.qcow2 TMPDIR=$PWD/tmp USE_TMPDIR=0 \
  timeout "${3:-300}" vm/bin/run-trial-vm > out/console 2>&1 < /dev/null || true
cat out/said
grep -q '^the end$' out/said && ! grep -q '^wrong' out/said
