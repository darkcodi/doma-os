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

for place in /sys/class/virtio-ports/*; do
  case $(cat "$place/name") in
    os.doma.screen) exec 3<>"/dev/${place##*/}" ;;
    com.redhat.spice.0) clipboard=/dev/${place##*/} ;;
  esac
done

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
  case $(cat "$place/device/name") in
    "Power Button") exec 4< "/dev/input/${place##*/}" ;;
    "QEMU Virtio Keyboard") exec 6< "/dev/input/${place##*/}" ;;
  esac
done
{ head -c 24 <&4 > /dev/null; echo o > /proc/sysrq-trigger; } &

# 24 bytes for everything that happens: the time, the kind (1 is a key), which one, and whether it is down.
{
  while set -- $(head -c 24 <&6 | od -An -tu2 -j16) && [ $# -gt 0 ]; do
    [ "$1" = 1 ] && echo "key $2 $3" >&3
  done
} &

# The agent for the clipboard, in the language of SPICE. All numbers have four bytes, the lowest first.
numbers() {
  local n
  for n; do
    printf '\\x%02x\\x%02x\\x%02x\\x%02x' $((n & 255)) $((n >> 8 & 255)) $((n >> 16 & 255)) $((n >> 24 & 255))
  done
}
tell() { # what for, a text that goes to the end, numbers
  local kind=$1 text=$2
  shift 2
  local size=$((4 * $# + ${#text}))
  printf "$(numbers 1 $((20 + size)) 1 "$kind" 0 0 "$size" "$@")%s" "$text" >&5
}
# QEMU hangs up when a window takes over the clipboard, so that both count from the start again.
while exec 5<>"$clipboard"; do
  # It gives content only to those who ask, and numbers what it copies. QEMU keeps a copy without a number to itself.
  tell 6 "" 0 $((1 << 5 | 1 << 17))
  while set -- $(head -c 28 <&5 | od -An -tu4) && [ $# = 7 ]; do
    head -c "$7" <&5 > /content
    case $4 in
      7) tell 8 "" 1 ;; # Something was copied outside. Ask for it as text.
      4)
        echo "pasted $(tail -c +5 /content)" >&3
        tell 7 "" 1 1 # And now something is copied inside.
        ;;
      8) tell 4 "made inside" 1 ;;
    esac
  done
  exec 5>&- # Only one can have it open.
done &

echo "A desktop" > /dev/tty0
echo ready >&3
while read -r order <&3; do
  case $order in
    off) echo o > /proc/sysrq-trigger ;;
    restart) echo b > /proc/sysrq-trigger ;;
    panic) echo c > /proc/sysrq-trigger ;;
  esac
done
sleep 1000
