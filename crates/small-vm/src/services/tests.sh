#!/usr/bin/bash
# Runs the tests as the person who has signed in.
export RUST_TEST_THREADS=1 DOMA_TEST_VM=yes HOME=/tmp/amber
mkdir -p $HOME
[ -e /work/hwsim.ko.xz ] && export DOMA_TEST_WIFI=yes
[ -e /work/btvirt ] && export DOMA_TEST_BLUETOOTH=yes
code=0
/work/real --ignored --nocapture --skip afterwards "$(cat /work/arguments)" || code=1
/work/contract --ignored "$(cat /work/arguments)" || code=1
# These two leave the machine without its routers.
[ -s /work/arguments ] || /work/real --ignored --nocapture afterwards || code=1
echo $code > /out/code
