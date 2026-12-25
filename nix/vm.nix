# Runs a Doma system in a virtual machine, with programs straight from the Nix store of the computer it runs on. There is
# no image to build after a change, so this is the quick way to see something running.
#
# The disk is laid out as on a real computer: a clean root, persistent storage and previous roots. A machine makes its own
# at the first start, in the file `DOMA_DISK` or else in the folder it is started from, and goes on with it after that.
{
  config,
  lib,
  modulesPath,
  ...
}:
let
  inherit (config.virtualisation.host) pkgs;

  # As the installer leaves it. The first start makes the root.
  subvolumes = removeAttrs (import ./disk.nix { inherit lib; }).subvolumes [ "root" ];
  empty =
    pkgs.runCommand "doma-disk.qcow2"
      {
        nativeBuildInputs = with pkgs; [
          btrfs-progs
          mkpasswd
          qemu-utils
          util-linux
        ];
      }
      ''
        mkdir -p content/{${lib.concatStringsSep "," (lib.attrNames subvolumes)}}
        accounts=content/persistent/doma/accounts
        mkdir -p $accounts
        echo ${lib.escapeShellArg config.doma.virtual.password} |
          mkpasswd --stdin --method=sha512crypt --salt=onlyfortesting > $accounts/${config.doma.owner}.hash
        chmod 600 $accounts/*
        truncate --size=${toString config.virtualisation.diskSize}M disk.raw
        # Everything belongs to root, whoever builds this. `fakeroot` isn't enough: it doesn't reach the subvolumes.
        unshare --map-root-user mkfs.btrfs --quiet --rootdir content ${
          lib.concatMapStringsSep " " (name: "--subvol rw:${name}") (lib.attrNames subvolumes)
        } disk.raw
        qemu-img convert -f raw -O qcow2 disk.raw $out
      '';
  disk = pkgs.writeShellScript "doma-disk" ''
    set -euo pipefail
    disk=''${DOMA_DISK:-doma.qcow2}
    if [ ! -e "$disk" ]; then
      cp --no-preserve=mode ${empty} "$disk.new"
      mv "$disk.new" "$disk"
    fi
    # A comma ends a value for QEMU, and two of them stand for one.
    path=$(realpath "$disk")
    echo "''${path//,/,,}"
  '';
in
{
  imports = [ (modulesPath + "/virtualisation/qemu-vm.nix") ];

  options.doma.virtual.password = lib.mkOption {
    type = lib.types.str;
    default = config.doma.owner;
    defaultText = "the login name";
    description = "The password of the owner on a new disk. Everyone can read it, so it is only for machines that are thrown away.";
  };

  config = {
    doma.disk.device = "/dev/disk/by-id/virtio-doma";
    # QEMU starts the kernel itself, so there is no boot menu.
    boot.loader.systemd-boot.enable = false;
    boot.loader.grub.enable = false;

    virtualisation = {
      useDefaultFilesystems = false;
      fileSystems = config.doma.disk.mounts;
      memorySize = lib.mkDefault 2048;
      cores = lib.mkDefault 2;
      diskSize = lib.mkDefault 6144;
      diskImage = null;
      qemu.drives = [
        {
          name = "doma";
          file = ''"$(${disk})"'';
          driveExtraOpts.cache = "writeback";
          driveExtraOpts.werror = "report";
          deviceExtraOpts.serial = "doma";
        }
      ];
      # What Doma's compositor draws on.
      qemu.options = [
        "-vga none"
        "-device virtio-gpu-pci"
        "-device virtio-keyboard-pci"
        "-device virtio-tablet-pci"
      ];
    };
  };
}
