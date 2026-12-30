#!/usr/bin/bash
# What the machine starts with. There is nothing yet but the few programs that machine.rs has packed, so it gets the folders
# of the computer around it and goes on in there.
export PATH=/usr/bin:/usr/sbin MODULE_DIR=/usr/lib/modules
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
modprobe -a virtio_pci 9pnet_virtio 9p
mount -t tmpfs -o mode=755 root /new
mkdir -p /new/{usr,nix,work,out,proc,sys,dev,run,tmp,etc,var,root,home}
for name in bin lib lib64 sbin; do ln -s usr/$name /new/$name; done
options=trans=virtio,version=9p2000.L,msize=262144
mount -t 9p -o $options,cache=loose,ro usr /new/usr
mount -t 9p -o $options,cache=loose,ro work /new/work
[ -e /new/work/has-nix ] && mount -t 9p -o $options,cache=loose,ro nix /new/nix
mount -t 9p -o $options,cache=none out /new/out
cp -r /new/work/etc /new/; chmod -R go-w /new/etc
if [ -e /new/work/system ]; then
  # Where NixOS looks for the drivers of the kernel, and systemd for itself.
  mount -t tmpfs -o mode=755 run /new/run
  for name in booted-system current-system; do ln -s "$(</new/work/system)" /new/run/$name; done
fi
unset MODULE_DIR
exec switch_root /new /usr/bin/bash /work/start
