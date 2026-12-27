#!/usr/bin/bash
# What a computer has before anybody signs in: networks in the air, and an encrypted drive that somebody made elsewhere.
set -x
ask() { echo "$1" > /out/ask-setup.new; mv /out/ask-setup.new /out/ask-setup; until [ -e /out/answer-setup ]; do sleep .02; done; rm /out/answer-setup; }

modprobe -a usb_storage uas dm_crypt vfat hci_vhci
ask '{"execute":"device_add","arguments":{"driver":"usb-storage","drive":"locked","id":"locked","removable":true}}'
until [ -b /dev/disk/by-id/usb-*-0:0 ]; do udevadm settle; sleep .05; done
drive=$(realpath /dev/disk/by-id/usb-*-0:0)
printf 'open sesame' | cryptsetup luksFormat --batch-mode --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file - "$drive"
printf 'open sesame' | cryptsetup open --key-file - "$drive" making
mkfs.ext4 -q -L Secrets -E root_owner=1000:1000 /dev/mapper/making
cryptsetup close making
sync
ask '{"execute":"device_del","arguments":{"id":"locked"}}'
while [ -b "$drive" ]; do sleep .05; done

if [ -e /work/btvirt ]; then
  # Two computers near each other: this one, and one that plays the headphones.
  /work/btvirt -l2 > /out/btvirt 2>&1 &
  until [ -d /sys/class/bluetooth/hci1 ]; do sleep .05; done
fi

[ -e /work/hwsim.ko.xz ] || exit 0
modprobe mac80211
insmod /work/hwsim.ko.xz radios=6
udevadm settle
# The first radio belongs to this computer. The others are routers, in a place of their own.
ip netns add air
mkdir -p /run/air
router() {
  number=$1; name=$2; shift 2
  iw phy phy$number set netns name air
  { echo 'network={'; echo "ssid=\"$name\""; echo mode=2; echo frequency=2412
    printf '%s\n' "$@"; echo '}'; } > /run/air/$number
  ip -n air address add 10.0.$number.1/24 dev wlan$number
  ip netns exec air wpa_supplicant -B -D nl80211 -i wlan$number -c /run/air/$number -f /out/router-$number
}
wpa3='key_mgmt=SAE proto=RSN pairwise=CCMP group=CCMP ieee80211w=2'
router 1 'Doma Home' key_mgmt=WPA-PSK proto=RSN pairwise=CCMP group=CCMP 'psk="right password"'
router 2 'Doma Guest' key_mgmt=NONE
router 3 'Doma Three' $wpa3 'psk="right password"'
router 4 'Doma Hidden' $wpa3 'psk="right password"' ignore_broadcast_ssid=1
router 5 'Doma Mute' key_mgmt=NONE
# The last one is a router that is broken: it gives nobody an address.
ip netns exec air dnsmasq --user=root --port=0 --conf-file=/dev/null --leasefile-ro --bind-dynamic --dhcp-authoritative \
  --interface=wlan1 --interface=wlan2 --interface=wlan3 --interface=wlan4 \
  --dhcp-range=10.0.1.10,10.0.1.50,1h --dhcp-range=10.0.2.10,10.0.2.50,1h \
  --dhcp-range=10.0.3.10,10.0.3.50,1h --dhcp-range=10.0.4.10,10.0.4.50,1h
