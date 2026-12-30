#!/usr/bin/bash
# Runs the tests as root.
export RUST_TEST_THREADS=1 DOMA_TEST_VM=yes DOMA_TEST_PROGRAMS=/work/programs DOMA_TEST_DRIVES=/drives HOME=/root
export PATH=/usr/bin:/usr/sbin
code=0
/work/program --ignored --nocapture "$(cat /work/arguments)" || code=1
echo $code > /out/code
