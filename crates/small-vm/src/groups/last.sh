#!/usr/bin/bash
# Runs as root once the person has signed out, looks whether what they left in Terminal goes on, and turns the machine off.
if [ -e /out/stays ]; then
  left=$(</out/stays)
  # systemd's manager for the person ends ten seconds after their last session.
  sleep 15
  { kill -0 "$left" && systemctl is-active --quiet user@1000.service; } || { echo "$left should go on after signing out"; echo 1 > /out/code; }
  # And once it has ended, nothing keeps the session.
  kill -KILL "$left"
  # systemd gives this script 45 seconds in all.
  while [ $SECONDS -lt 35 ] && systemctl is-active --quiet user@1000.service; do sleep .2; done
  if systemctl is-active --quiet user@1000.service; then
    echo "something still keeps the session"; loginctl; systemctl status user-1000.slice; echo 1 > /out/code
  fi
fi >> /out/words 2>&1
journalctl --no-pager -o short-monotonic > /out/journal
sync
echo o > /proc/sysrq-trigger
