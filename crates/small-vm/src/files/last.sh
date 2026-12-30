#!/usr/bin/bash
# Turns the machine off once the tests are over.
export PATH=/usr/bin:/usr/sbin
dmesg > /out/journal
sync
echo o > /proc/sysrq-trigger
