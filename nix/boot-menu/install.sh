# Puts the menu with the versions on the partition that a computer starts from, and tells the firmware to begin with it.
#
#   doma-install-boot-menu PROGRAM NOTES PARTITION [--register]
#
# systemd-boot stays where it is, as the next one on the list of the firmware. Whatever happens to the menu, the firmware goes
# on with that. So the menu is only put before it if it is on the list.
program=$1 notes=$2 partition=$3 register=${4:-}
folder=$partition/EFI/doma
mkdir -p "$folder"

# A file is whole or it isn't there: the power can fail at any time.
put() {
  cmp --silent "$1" "$2" && return 1
  cp "$1" "$2.new"
  sync "$2.new"
  mv "$2.new" "$2"
  sync --file-system "$2"
}
# A new program gets a new chance.
if put "$program" "$folder/menu.efi" || [ ! -e "$folder/state" ]; then
  head --bytes=512 /dev/zero | tr '\0' '\n' > "$folder/state"
fi
# The words of each version, which Doma writes down when it makes one.
words=/var/lib/doma/activation/versions
all=$(mktemp)
trap 'rm -f "$all"' EXIT
cat "$notes" > "$all"
[ ! -e "$words" ] || cat "$words" >> "$all"
put "$all" "$folder/menu.conf" || true

[ "$register" = --register ] || exit 0
list=$(efibootmgr)
number() { sed -n "s/^Boot\([0-9A-F]\{4\}\)\*\? .*$1.*/\1/pI" <<< "$list" | head -n 1; }
order=$(sed -n 's/^BootOrder: //p' <<< "$list")
next=$(number 'systemd-bootx64\.efi')
if [ -z "$next" ] || [[ ,$order, != *,$next,* ]]; then
  echo "The firmware doesn't know systemd-boot, so the menu isn't put before it." >&2
  exit 0
fi
own=$(number '[\\/]EFI[\\/]doma[\\/]menu\.efi')
if [ -z "$own" ]; then
  device=$(findmnt --noheadings --output SOURCE --mountpoint "$partition")
  disk=/dev/$(lsblk --noheadings --nodeps --output PKNAME "$device")
  part=$(lsblk --noheadings --nodeps --output PARTN "$device" | tr -d ' ')
  efibootmgr --quiet --create --disk "$disk" --part "$part" --label "Doma" --loader '\EFI\doma\menu.efi'
elif [[ $order != "$own"* ]]; then
  rest=$(tr ',' '\n' <<< "$order" | sed "/^$own\$/d" | paste --serial --delimiters=,)
  efibootmgr --quiet --bootorder "$own,$rest"
fi
