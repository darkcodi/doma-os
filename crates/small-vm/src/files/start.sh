#!/usr/bin/bash
# The drives, and then systemd. NixOS has it in a place of its own.
export PATH=/usr/bin:/usr/sbin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
modprobe -a virtio_blk btrfs ext4 fuse overlay
for drive in /sys/block/vd*; do
  name=$(<$drive/serial)
  mkdir -p "/drives/$name"; mount "/dev/${drive##*/}" "/drives/$name"
done
chmod 1777 /tmp
for systemd in /run/booted-system/systemd/lib/systemd/systemd /usr/lib/systemd/systemd; do
  [ -x $systemd ] && exec $systemd
done
