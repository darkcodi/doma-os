# Doma's menu with the versions (`crates/boot-menu`) on the partition that a computer starts from.
#
#   doma-boot-menu install PARTITION NOTES PROGRAM   Puts it there, and in front of systemd-boot on the list of the firmware
#   doma-boot-menu names PARTITION NOTES             Only what the versions are called, if the menu is there
#   doma-boot-menu remove PARTITION                  Takes away everything that `install` has brought, and nothing else
#
# Three things always hold, also if the power fails between any two steps (crates/fakes/tests/boot_menu.rs):
#
# - systemd-boot and its entry on the firmware's list stay as they are, and so does the place where every firmware looks,
#   EFI/BOOT. If anything is wrong with the menu, the firmware goes on with systemd-boot, which comes right after it.
# - The firmware only begins with the menu once all of it is on the disk.
# - A file is the old one or the new one, and never a part of one. If the partition is full, the old one stays.
what=$1 partition=$2 notes=${3:-} program=${4:-}
versions=${DOMA_VERSIONS:-/var/lib/doma/activation/versions}
kernel=${DOMA_SYS:-/sys}
folder=$partition/EFI/doma
say() { echo "Doma's menu before the start: $*" >&2; }

# systemd starts this again if the file is there at the end (`nix/modules/boot-menu.nix`). So it goes before the list is read:
# whatever comes after that gets a turn of its own.
[ "$what" != names ] || rm --force "$versions-changed" || true

# A new version and a new name can come at the same time.
exec 9< "$partition"
flock --timeout 60 9

work=$(mktemp --directory)
trap 'rm -rf "${work:?}"' EXIT

# Replaces a file. Each step says by itself whether it has worked, because whoever calls this may look at the result, and
# then bash wouldn't stop at a failure.
put() {
  # What a power cut may have left, also if the file itself is the right one by now.
  rm --force "$2.new"
  ! cmp --silent "$1" "$2" || return 0
  if cp "$1" "$2.new" && sync "$2.new" && cmp --silent "$1" "$2.new" && mv --force "$2.new" "$2"; then
    sync --file-system "$2"
  else
    rm --force "$2.new"
    say "$2 couldn't be written, so it stays as it was."
    return 1
  fi
}

# What the menu reads: its size, and a line for each commit and for each version of the system. Anybody can read it, because the
# partition isn't encrypted. So there is nothing in it but what NOTES has and the numbers, times and names of the versions
# (docs/SECURITY.md).
put_names() {
  cp "$notes" "$work/menu.conf"
  if [ -r "$versions" ]; then
    cat "$versions" > "$work/versions"
    # The menu reads no more than 64 KiB. The commits come first, because without them, a choice only leads to a system.
    { grep --text -E '^(here|commit) ' "$work/versions"; grep --text '^version ' "$work/versions"; } |
      head --bytes=60000 >> "$work/menu.conf" || true
  fi
  put "$work/menu.conf" "$folder/menu.conf"
}

# --- The list of the firmware

look() { list=$(efibootmgr); order=$(sed -n 's/^BootOrder: //p' <<< "$list"); }
# The numbers of the entries that lead to this file on this partition. The same file can be on another disk as well.
entries() { sed -n "/,$id,/I{s/^Boot\([0-9A-F]\{4\}\)[* ].*[\\/]$1/\1/Ip}" <<< "$list"; }
look_for_partition() {
  device=$(findmnt --noheadings --types vfat --output SOURCE --mountpoint "$partition")
  id=$(blkid --probe --match-tag PART_ENTRY_UUID --output value "$device")
  [[ $id =~ ^[0-9a-fA-F-]+$ ]] || { say "$partition has no ID that the firmware could find it by."; return 1; }
  # From the kernel. `lsblk` asks udev, and while Doma is being installed, there is none in here.
  block=$(realpath "$kernel/class/block/$(basename "$(realpath "$device")")")
}
menu='EFI[\\/]doma[\\/]menu\.efi' systemd_boot='EFI[\\/]systemd[\\/]systemd-bootx64\.efi'

# Puts the menu right before systemd-boot, wherever that is on the list. Everything else keeps its place.
register() {
  local number next='' own wanted=''
  look
  for number in ${order//,/ }; do
    if [ -z "$next" ] && grep --quiet "$number" <<< "$(entries "$systemd_boot")"; then next=$number; fi
  done
  if [ -z "$next" ]; then
    say "the firmware doesn't have systemd-boot on its list, so the menu isn't put before it."
    return 0
  fi
  own=$(entries "$menu" | head --lines=1)
  if [ -z "$own" ]; then
    # Not on the list yet. That is one more step, so that it has its right place from the beginning.
    efibootmgr --quiet --create-only --label Doma --loader '\EFI\doma\menu.efi' \
      --disk "/dev/$(basename "$(dirname "$block")")" --part "$(cat "$block/partition")"
    look
    own=$(entries "$menu" | head --lines=1)
    [ -n "$own" ] || { say "the firmware hasn't kept the entry."; return 1; }
  fi
  # `efibootmgr --inactive --bootnum NUMBER` turns it off, and then it stays off.
  grep --quiet "^Boot$own\*" <<< "$list" || return 0
  for number in ${order//,/ }; do
    [ "$number" != "$own" ] || continue
    [ "$number" != "$next" ] || wanted+=$own,
    wanted+=$number,
  done
  [ "${wanted%,}" = "$order" ] || efibootmgr --quiet --bootorder "${wanted%,}"
}

case $what in
  install)
    if [ ! -e "$partition/EFI/systemd/systemd-bootx64.efi" ]; then
      say "there is no systemd-boot on $partition that it could lead to."
      exit 1
    fi
    mkdir --parents "$folder"
    # What the menu notes about its starts (`crates/boot-menu/src/trust.rs`). A new program gets a new chance, and the note
    # goes first: otherwise the new one would have the old one's note if the power failed in between.
    if ! cmp --silent "$program" "$folder/menu.efi" || [ "$(stat --format=%s "$folder/state" 2> /dev/null)" != 512 ]; then
      head --bytes=512 /dev/zero | tr '\0' '\n' > "$work/state"
      put "$work/state" "$folder/state"
    fi
    put_names
    put "$program" "$folder/menu.efi"
    look_for_partition
    register
    ;;
  names)
    [ ! -e "$folder/menu.efi" ] || put_names
    ;;
  remove)
    failed=''
    # The entry goes first, so that there is never one that leads nowhere. Files that are still there do nothing.
    if look_for_partition && look; then
      for number in $(entries "$menu"); do
        efibootmgr --quiet --delete-bootnum --bootnum "$number" || failed=yes
      done
    else
      failed=yes
    fi
    for name in menu.efi menu.conf state; do rm --force "$folder/$name" "$folder/$name.new"; done
    if [ -d "$folder" ]; then rmdir --ignore-fail-on-non-empty "$folder"; sync --file-system "$partition"; fi
    [ -z "$failed" ] || { say "it is gone, but the firmware may still have it on its list."; exit 1; }
    ;;
  *) sed -n '3,5s/^# *//p' "$0" >&2; exit 2 ;;
esac
