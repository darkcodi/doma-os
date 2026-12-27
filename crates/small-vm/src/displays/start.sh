#!/usr/bin/bash
# Runs the tests on the displays of the machine. `/work/program` is tests/drm.rs of the compositor.
export PATH=/usr/bin:/usr/sbin HOME=/root LANG=C.UTF-8
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
mkdir -p /dev/pts /dev/shm; mount -t devpts pts /dev/pts; mount -t tmpfs shm /dev/shm
mount -t configfs config /sys/kernel/config; mount -t debugfs debug /sys/kernel/debug
mkdir -p /run/user/0 /run/udev; chmod 700 /run/user/0
export XDG_RUNTIME_DIR=/run/user/0
modprobe -a virtio_gpu virtio_input evdev uinput vkms 2>/dev/null
/usr/lib/systemd/systemd-udevd --daemon
udevadm trigger --action=add; udevadm settle --timeout=20
chvt 1 2>/dev/null
SEATD=$(ls -d /nix/store/*seatd*/bin/seatd /usr/bin/seatd /usr/sbin/seatd 2>/dev/null | head -1)
if [ -n "$SEATD" ]; then "$SEATD" -g root -l error & until [ -S /run/seatd.sock ]; do sleep .01; done; export LIBSEAT_BACKEND=seatd; else export LIBSEAT_BACKEND=noop; fi
export DOMA_TEST_DISPLAYS=yes RUST_BACKTRACE=1
cd /tmp
# Each test has a process of its own, so that one that hangs or crashes leaves the displays to the next one.
code=0
for test in $(/work/program --list --ignored 2>/dev/null | sed -n 's/: test$//p' | grep -e "$(cat /work/arguments)"); do
  timeout -k 5 90 /work/program --ignored --exact --nocapture "$test" >> /out/words 2>&1 || code=1
done
echo $code > /out/code
sync
echo o > /proc/sysrq-trigger
sleep 60
