#!/usr/bin/env bash
# try.sh PROGRAMS WORK [SECONDS] [MACHINE]: builds the machine with the programs in the folder PROGRAMS, and starts it with a new disk in WORK. What it says is in
# WORK/out/said, and `wrong` stands in there for whatever isn't as it should be. PROGRAMS/bin has doma-keys-service, doma-keys-sign-in,
# doma-guard-service and the example `ask` of this crate, as Cargo has compiled them. Nobody asks anything in there.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
programs=$(realpath "$1")
mkdir -p "$2/out" "$2/tmp"
cd "$2"
nix build --impure -f "$here/${4:-machine.nix}" --argstr programs "$programs" -o vm
rm -f disk.qcow2 out/said empty*.qcow2
SHARED_DIR=$PWD/out NIX_DISK_IMAGE=$PWD/disk.qcow2 TMPDIR=$PWD/tmp USE_TMPDIR=0 \
  timeout "${3:-600}" vm/bin/run-trial-vm > out/console 2>&1 < /dev/null || true
cat out/said
grep -q '^the end$' out/said && ! grep -q '^wrong' out/said
