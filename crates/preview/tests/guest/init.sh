#!/bin/bash
# The whole system inside the machine of `tests/guest.rs`. It mounts what Doma hands over, writes down what it finds,
# and then does what it is told.
export PATH=/bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
for module in /modules/*; do insmod "$module"; done
mkdir -p /home/me /nix/store
mount -t virtiofs doma-store /nix/store
mount -t virtiofs doma-home /home/me

port=
for place in /sys/class/virtio-ports/*; do
  [ "$(cat "$place/name")" = os.doma.screen ] && port=/dev/${place##*/}
done
exec 3<>"$port"

# As the owner of the account inside, and not as root.
setpriv --reuid 1000 --regid 100 --clear-groups bash <<'ACCOUNT'
cd /home/me
{
  echo "store: $(ls -m /nix/store)"
  echo "store belongs to: $(stat -c %u:%g /nix/store/aaa-system)"
  echo "home belongs to: $(stat -c %u:%g .)"
  # Written like this, the words aren't in this script, which is in the store as well.
  echo "private: $(grep -rl kept-to-''yourself /home /nix/store)"
  echo "open: $(grep -rl shown-to-''everyone /home /nix/store | wc -l)"
  echo "graphics: $(head -n 1 /sys/class/drm/card0-Virtual-1/modes)"
  echo "sound: $(cat /proc/asound/cards)"
  echo "network: $(ls -m /sys/class/net)"
  echo "ports: $(cat /sys/class/virtio-ports/*/name)"
} > report
echo "second draft" >> "Your files/film/script.txt"
mkdir -p Pictures && echo "a sketch" > Pictures/sketch.png
ACCOUNT
# Root inside is nobody special outside.
echo "from root" > /home/me/root.txt
echo x > /nix/store/new 2>/dev/null && echo "store: writable" >> /home/me/report
echo x > /nix/store/aaa-system/init 2>/dev/null && echo "store: writable" >> /home/me/report

# Somebody may press the button right after hearing that the system is ready, so it is watched before that.
for place in /sys/class/input/event*; do
  [ "$(cat "$place/device/name")" = "Power Button" ] && exec 4< "/dev/input/${place##*/}"
done
{ head -c 24 <&4 > /dev/null; echo o > /proc/sysrq-trigger; } &
echo ready >&3
while read -r order <&3; do
  case $order in
    off) echo o > /proc/sysrq-trigger ;;
    panic) echo c > /proc/sysrq-trigger ;;
  esac
done
sleep 1000
