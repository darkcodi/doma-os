#!/usr/bin/bash
# Runs the tests as the person who has signed in.
export RUST_TEST_THREADS=1 DOMA_TEST_VM=yes DOMA_TEST_PROGRAMS=/work/programs HOME=/tmp/amber
mkdir -p $HOME
code=0
/work/program --ignored --nocapture "$(cat /work/arguments)" || code=1
echo $code > /out/code
