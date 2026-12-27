#!/usr/bin/bash
# Runs as root once the tests are over, and turns the machine off.
journalctl --no-pager -o short-monotonic > /out/journal
sync
echo o > /proc/sysrq-trigger
