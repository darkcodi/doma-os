#!/usr/bin/env bash
# run.sh SECONDS, in the folder with vm and out
mkdir -p vmtmp
SHARED_DIR=$PWD/out NIX_DISK_IMAGE=$PWD/disk.qcow2 TMPDIR=$PWD/vmtmp USE_TMPDIR=0 timeout "$1" vm/bin/run-trial-vm > out/console 2>&1 < /dev/null
