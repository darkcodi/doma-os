#!/usr/bin/env bash
# Starts Doma from memory, out of another Linux and without a USB drive (docs/INSTALLER.md, "Without a USB drive").
#
#   sudo mount -o ro,loop doma.iso /mnt
#   sudo bash /mnt/start-from-linux.sh            Try Doma. Restarting brings the other Linux back
#   sudo bash /mnt/start-from-linux.sh install    The same with the installer open
#
# The kernel of the other Linux loads Doma's kernel and the whole image into memory, and then hands the computer over.
# From then on, nothing is read from a disk, so the installer can erase it.
set -euo pipefail

no() {
  echo "$1" >&2
  exit 1
}

case "${1:-try}" in
  try) kernel='@tryKernel@' initrd='@tryInitrd@' words='@tryWords@' more=2500 ;;
  install) kernel='@installKernel@' initrd='@installInitrd@' words='@installWords@' more=4200 ;;
  *) no "Usage: sudo bash $0 [try | install]" ;;
esac

[ "$(id -u)" = 0 ] || no "Only root can do this. Put sudo in front of the command."
[ "$(uname -m)" = '@processor@' ] || no "This image is for computers with @processor@, and this one has $(uname -m)."
[ -d /sys/firmware/efi ] || no "This computer didn't start with UEFI, which Doma needs. Change that in its firmware."
secure=$(cat /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c 2> /dev/null | tail -c 1 | od -An -tu1 | tr -d ' ')
[ "$secure" != 1 ] || no "Secure Boot is on. Turn it off in the firmware first, because Doma doesn't support it yet."
command -v kexec > /dev/null || no "The program kexec is missing. It is in the package kexec-tools."
[ "$(cat /proc/sys/kernel/kexec_load_disabled 2> /dev/null)" != 1 ] ||
  no "This Linux doesn't allow starting another system from memory (kernel.kexec_load_disabled is 1)."

drive=$(cd "$(dirname "$0")" && pwd)
image=$(findmnt --noheadings --first-only --output SOURCE --target "$drive")
[ -b "$image" ] && [ -e "$drive/nix-store.squashfs" ] || no "Mount doma.iso and start this script from there."
bytes=$(blockdev --getsize64 "$image")

# Everything in megabytes. Memory holds the image twice for a moment, once packed as it was loaded.
size=$((bytes / 1000000))
memory() { awk -v name="$1:" '$1 == name { print int($2 * 1024 / 1000000) }' /proc/meminfo; }
need=$((size + more))
[ "$need" -ge $((2 * size + 700)) ] || need=$((2 * size + 700))
has=$(memory MemTotal)
[ "$has" -ge "$need" ] || no "Doma needs $need MB of memory for this, and this computer has $has MB. Use a USB drive instead."
free=$(memory MemAvailable)
[ "$free" -ge $((size + 500)) ] || no "Only $free MB of memory are free, and $((size + 500)) MB are needed. Close other programs and try again."
# One file of the archive below can't be larger.
[ "$bytes" -lt 4294967295 ] || no "This image has more than 4 GB, which is too large for this. Use a USB drive instead."

place=${TMPDIR:-/var/tmp}
free=$(($(df --output=avail --block-size=1 "$place" | tail -n 1) / 1000000))
[ "$free" -ge $((size + 500)) ] || no "$place has only $free MB left, and $((size + 500)) MB are needed for a moment."

echo "This closes all programs and starts Doma from memory. Save your work first."
read -r -p "Press Return to go on, or Ctrl+C to stop. "

work=$(mktemp -d "$place/doma.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

# The kernel unpacks every archive that it finds here, one after the other. Doma's own comes first, and then one with the
# image in it, in the format that `cpio` calls newc. nix/iso/memory.nix looks for /doma.iso.
all=$work/all
fill() { truncate --size=%4 "$all"; }
entry() {
  printf '070701%08X%08X%08X%08X%08X%08X%08X%08X%08X%08X%08X%08X%08X%s\0' \
    0 "$2" 0 0 1 0 "$3" 0 0 0 0 $((${#1} + 1)) 0 "$1" >> "$all"
  fill
}
echo "Reading the image"
cat "$drive$initrd" > "$all"
fill
entry doma.iso $((0100444)) "$bytes"
cat "$image" >> "$all"
fill
entry 'TRAILER!!!' 0 0

echo "Loading it into memory"
kexec --kexec-file-syscall --load "$drive$kernel" --initrd="$all" --command-line="$words" ||
  no "This Linux couldn't load Doma into memory. Nothing has changed."
rm -rf "$work"

echo "Starting Doma"
systemctl kexec
