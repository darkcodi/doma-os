# The system of a preview starts from nothing but its kernel, its store and a home folder, signs in by itself and turns
# itself off when somebody presses the power button. The machine is put together as `crates/preview` does it.
{
  pkgs,
  nixosSystem,
  package,
}:
let
  inherit (pkgs) lib;
  system =
    (nixosSystem [
      ../example.nix
      ../preview.nix
      (
        { config, ... }:
        {
          doma = {
            inherit package;
            # A shared profile doesn't say whose it is.
            setup = lib.mkForce (removeAttrs (lib.importJSON ./setup.json) [ "account" ]);
            computer = lib.mkForce "preview";
          };
          nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
          # In place of a session: says what it finds, and waits.
          services.greetd.settings.initial_session.command = lib.mkForce (
            pkgs.writeShellScript "session" ''
              id --user --name > ~/who
              findmnt --noheadings --output FSTYPE / > ~/root
              touch /nix/store/x 2> /dev/null || echo read-only > ~/store
              sudo -n id --user --name > ~/sudo
              systemctl --failed --no-legend --plain > ~/failed
              sync
              echo "The session is there" | sudo -n tee /dev/ttyS0
              exec sleep infinity
            ''
          );
        }
      )
    ]).config.system.build.toplevel;
in
pkgs.runCommand "doma-preview"
  {
    requiredSystemFeatures = [ "kvm" ];
    nativeBuildInputs = [
      pkgs.qemu_kvm
      pkgs.virtiofsd
    ];
  }
  ''
    mkdir home
    share() { # name, folder, owner and group inside, more options
      virtiofsd --socket-path=$1.sock --shared-dir=$2 --sandbox=none --log-level=error \
        --translate-uid=squash-host:0:$3:4294967295 --translate-uid=squash-guest:0:$(id -u):4294967295 \
        --translate-gid=squash-host:0:$4:4294967295 --translate-gid=squash-guest:0:$(id -g):4294967295 "''${@:5}" &
      while [ ! -S $1.sock ]; do sleep 0.1; done
    }
    share store /nix/store 0 0 --readonly
    share home $PWD/home 1000 100

    mkfifo monitor.in monitor.out console
    timeout 300 qemu-system-${pkgs.stdenv.hostPlatform.qemuArch} \
      -nodefaults -no-user-config -display none -cpu max -smp 2 -m 1536 \
      -machine accel=kvm,memory-backend=memory \
      -object memory-backend-memfd,id=memory,size=1536M,share=on \
      -kernel ${system}/kernel -initrd ${system}/initrd \
      -append "console=ttyS0 $(cat ${system}/kernel-params) init=${system}/init" \
      -chardev socket,id=store,path=store.sock -device vhost-user-fs-pci,chardev=store,tag=doma-store \
      -chardev socket,id=home,path=home.sock -device vhost-user-fs-pci,chardev=home,tag=doma-home \
      -device virtio-gpu-pci -monitor pipe:monitor -serial pipe:console &
    machine=$!
    exec 3> monitor.in 4< console
    cat monitor.out > /dev/null &

    while read -r line <&4; do
      echo "$line"
      case $line in *"The session is there"*) break ;; esac
    done
    # Whatever else the system says on its way down.
    cat <&4 &
    echo system_powerdown >&3
    wait $machine

    cd home
    head -v who root store sudo failed
    [ "$(< who)" = visitor ]
    [ "$(< root)" = tmpfs ]
    [ "$(< store)" = read-only ]
    [ "$(< sudo)" = root ]
    [ ! -s failed ]
    # What the account has made belongs to whoever looks at it from outside.
    [ "$(stat --format %u who)" = "$(id -u)" ]
    touch $out
  ''
