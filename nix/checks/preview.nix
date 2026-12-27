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
              cat ~/.config/doma/doma.toml > ~/profile
              busctl list --acquired --activatable --no-legend | grep -c 'os\.doma\.' > ~/helpers
              touch /nix/store/x 2> /dev/null || echo read-only > ~/store
              sudo -n id --user --name > ~/sudo
              # From the set of apps, which this system has for good.
              hello > ~/app
              cat /etc/profiles/per-user/visitor/doma/apps.json > ~/apps
              systemctl --failed --no-legend --plain > ~/failed
              sync
              # Not a line on the console, where the system writes whenever it likes.
              touch ~/there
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
    mkdir -p home/.config/doma
    echo "The author's" > home/.config/doma/doma.toml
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

    # Whatever the system says from its start to its end.
    cat <&4 &
    while [ ! -e home/there ]; do
      kill -0 $machine
      sleep 0.5
    done
    # Whoever listens to the button may not be there yet. And the machine can be gone between the question and the press.
    trap "" PIPE
    while kill -0 $machine 2> /dev/null; do
      echo system_powerdown >&3 || true
      sleep 1
    done
    wait $machine

    cd home
    head -v who root profile helpers store sudo app apps failed
    [ "$(< who)" = visitor ]
    [ "$(< root)" = tmpfs ]
    # The one that was put there, and not an empty folder in its place.
    [ "$(< profile)" = "The author's" ]
    [ "$(< helpers)" = 0 ]
    [ "$(< store)" = read-only ]
    [ "$(< sudo)" = root ]
    [ "$(< app)" = "Hello, world!" ]
    [ "$(< apps)" = '{"apps":["hello"],"in-system":[]}' ]
    [ ! -s failed ]
    # What the account has made belongs to whoever looks at it from outside.
    [ "$(stat --format %u who)" = "$(id -u)" ]
    touch $out
  ''
