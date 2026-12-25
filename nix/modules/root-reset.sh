# doma-root-reset DEVICE
#
# Puts an empty subvolume in place of the root and keeps the one before among the previous roots, under the time of this
# boot. Runs in the initrd, before the root is mounted.
#
# The power can fail at any point. Every step is a single change of the file system, and the next boot goes on from
# whatever is there. Nothing is ever erased here but an empty root that was never used: the folder helper erases previous
# roots, and counts their days from the boot that replaced them.
set -euo pipefail

device=$1
top=/run/doma-root-reset

mkdir -p "$top"
mount -t btrfs -o subvolid=5,noatime "$device" "$top"
leave() {
  umount "$top"
  rmdir "$top"
}
trap leave EXIT

replace() {
  [ -e "$top/old-roots" ] || btrfs --quiet subvolume create "$top/old-roots" || return
  if [ -e "$top/root.new" ]; then
    btrfs --quiet subvolume delete "$top/root.new" || return
  fi
  btrfs --quiet subvolume create "$top/root.new" || return

  if [ -e "$top/root" ]; then
    local now name number=1
    now=$(date --utc +%Y-%m-%dT%H-%M-%SZ) || return
    name=$now
    # The clock may have been here before, for example when its battery is empty.
    while [ -e "$top/old-roots/$name" ]; do
      number=$((number + 1))
      name=$now-$number
    done
    # Never a copy. A subvolume that can't be renamed would otherwise be read and written for minutes.
    mv --no-copy --no-target-directory "$top/root" "$top/old-roots/$name" || return
    echo "The previous root is now old-roots/$name."
  fi
  mv --no-copy --no-target-directory "$top/root.new" "$top/root"
}

if ! replace; then
  # Most likely the disk is full. With the root from before, the computer starts and its owner can make room. The folder
  # helper notices that this root was in use already.
  if [ -e "$top/root" ]; then
    echo "The root couldn't be replaced, so this start isn't a clean one." >&2
  else
    echo "There is no root, and none could be made." >&2
    exit 1
  fi
fi

# Accounts get their numbers in the next step, and those have to last. Nothing else has made this folder on a new disk.
if [ -d "$top/persistent" ]; then
  mkdir -p "$top/persistent/system/var/lib/nixos"
fi
