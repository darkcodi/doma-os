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

# The system writes its accounts to the new root before anybody can sign in, so a disk without any room would lock its
# owner out. That is why some is set aside while there is plenty. The start that needs it gives it up, and a later one
# takes it back.
make_room() {
  local reserve=$top/persistent/doma/reserve blocks size free
  [ -d "$top/persistent" ] || return 0
  read -r blocks size < <(stat --file-system --format "%a %S" "$top") || return
  free=$((blocks * size / 1024 / 1024))
  if [ "$free" -lt 256 ] && [ -e "$reserve" ]; then
    echo "The disk is full. Giving up the room that was set aside."
    rm "$reserve" && btrfs filesystem sync "$top" || return
  elif [ "$free" -gt 2048 ] && [ ! -e "$reserve" ]; then
    mkdir -p "$top/persistent/doma" &&
      rm -f "$reserve.new" &&
      fallocate --length 512MiB "$reserve.new" &&
      mv --no-copy "$reserve.new" "$reserve" || return
  fi
}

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

make_room || echo "No room could be set aside or given up." >&2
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
