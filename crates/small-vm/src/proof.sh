#!/usr/bin/bash
# PID 1 in the disposable machine. Only this script starts a privileged proof.
export PATH=/usr/bin:/usr/sbin DOMA_TEST_VM=yes HOME=/root
exec >/out/words 2>&1
finish() {
  echo "$?" > /out/code
  dmesg > /out/journal
  sync
  echo o > /proc/sysrq-trigger
}
trap finish EXIT
set -eu
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mount -t cgroup2 none /sys/fs/cgroup
mount -t securityfs none /sys/kernel/security
chmod 1777 /tmp
proof=$(</work/proof)
echo "$proof on Linux $(uname -r) with $(</sys/kernel/security/lsm)"
install -D "/work/$proof" "/opt/proof/$proof"
cd /opt/proof
case "$proof" in
  before)
    install /work/probe libfirst_access.so
    install /usr/bin/false false
    mapfile -t packages </work/packages
    before=(./before 1000 1000 "$PWD/libfirst_access.so" "$PWD/false")
    # Pair the first app with the digest of the second. It must fail before launch.
    wrong=("${packages[@]}")
    wrong[3]=${packages[5]}
    if "${before[@]}" "${wrong[@]}" > /tmp/rejected 2>&1; then
      echo 'The launcher accepted the wrong package.'
      exit 1
    fi
    grep -q 'wrong package' /tmp/rejected || { cat /tmp/rejected; exit 1; }
    echo "The launcher rejected the wrong package."
    "${before[@]}" "${packages[@]}"
    ;;
  project_files)
    mount -t bpf none /sys/fs/bpf
    ./project_files
    ;;
  shared_net|managed)
    if [ "$proof" = managed ] && [ -f /work/owner-bus ]; then
      # Only the guest's temporary root. Keep the three peers in one root-owned build.
      install -m555 /work/doma-permission-service /work/doma-portal .
      ln managed doma-room
      mkdir -p system/sw/bin
      ln -s "$PWD"/doma-{room,portal,permission-service} system/sw/bin/
      for link in booted-system current-system; do ln -sfnT "$PWD/system" "/run/$link"; done
      install -d -m700 -o 65534 -g 65534 /home/fixture /home/fixture/permissions /run/user/65534
      DOMA_PROOF_SHA256="$(</work/digest)" ./doma-room --isolated --owner-bus
      echo "$proof passed."
      exit 0
    fi
    if [ "$proof" = managed ]; then
      modprobe nft_socket
      ln -sfnT "$(</work/current-system)" /run/current-system
      mount -t bpf none /sys/fs/bpf
      DOMA_PROOF_GREP=$(realpath /usr/bin/grep)
      DOMA_PROOF_DENIED=$(realpath /usr/bin/false)
      export DOMA_PROOF_GREP DOMA_PROOF_DENIED DOMA_PROOF_SHA256="$(</work/digest)"
    fi
    modprobe -a veth nfnetlink_queue nft_queue tcp_diag udp_diag
    install /work/nft nft
    args=(--isolated)
    if [ "$proof" = managed ] && [ -f /work/claude ]; then
      # The usual init makes a symlink. This guest needs the real NixOS mount point
      # and space for the verified archive and its private extraction together.
      unlink /lib64
      mkdir /lib64
      mount -o remount,size=1050M /run
      cp -r /work/public /opt/proof/home
      chown -R 65534:65534 /opt/proof/home
      mount -t tracefs none /sys/kernel/tracing
      args+=(--claude)
    elif [ "$proof" = managed ] && [ -f /work/galculator ]; then
      # NixOS fonts.conf includes /etc/fonts/conf.d by absolute name.
      # Only the managed child mounts its fresh tmpfs at this target.
      ln -sT /run/current-system/etc/fonts /etc/fonts
      ln -sT /run/doma-launch/runtime /dev/shm
      args+=(--galculator)
    elif [ "$proof" = managed ] && [ -f /work/capture ]; then
      args+=(--capture)
    elif [ "$proof" = managed ] && [ -f /work/firefox ]; then
      mkdir -p /dev/shm
      mount -t tmpfs -o mode=1777,nosuid,nodev tmpfs /dev/shm
      args+=(--firefox)
    elif [ "$proof" = managed ] && [ -f /work/build-env ]; then
      install -Dm555 /work/cargo /opt/proof/bin/cargo
      install -m444 /work/cargo.sha256 /opt/proof/cargo.sha256
      if [ -f /work/push ]; then args+=(--push); else args+=(--cargo); fi
    elif [ "$proof" = managed ]; then
      # Exercise GTK's shared memory fallback in the XDG profile worker.
      ln -sT /run/doma-launch/runtime /dev/shm
    fi
    PATH="$PWD:$PATH" "./$proof" "${args[@]}"
    ;;
  *) exit 1 ;;
esac
echo "$proof passed."
