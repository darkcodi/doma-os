# A disk with a complete Doma system on it, laid out as the installer does it: partitions, boot menu, clean root and
# persistent storage. `system.build.diskoImages` is a folder with `doma.qcow2`.
#
# It starts like a real computer, so it shows what `vm.nix` can't: the boot menu, going back, and switching to another
# version. Building it takes a virtual machine and more than a minute.
{ config, lib, ... }:
let
  cfg = config.doma.virtual;
in
{
  options.doma.virtual = {
    password = lib.mkOption {
      type = lib.types.str;
      default = config.doma.owner;
      defaultText = "the login name";
      description = "The password of the owner. Everyone can read it, so change it before anything matters.";
    };
    size = lib.mkOption {
      type = lib.types.str;
      default = "20G";
      description = "How large the disk is. The file grows only with what is on it.";
    };
    passphrase = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "A file with the passphrase of the disk. Without one, it isn't encrypted. Everyone can read it.";
    };
  };

  config = {
    doma.disk = {
      device = "/dev/disk/by-partlabel/disk-doma-system";
      boot = "/dev/disk/by-partlabel/disk-doma-boot";
    };
    # The firmware of a virtual machine starts what is in the usual place.
    boot.loader.efi.canTouchEfiVariables = false;
    boot.initrd.availableKernelModules = [
      "virtio_blk"
      "virtio_pci"
    ];

    disko = {
      # What is mounted where is known already, from `storage.nix`.
      enableConfig = false;
      memSize = 2048;
      imageBuilder.imageFormat = "qcow2";
      # Its small machine mounts the new disk right after mkfs. On a busy computer that comes before the kernel has loaded the
      # driver by itself, and mount then takes the disk for something else ("fuseblk: Unknown parameter 'subvol'").
      imageBuilder.extraRootModules = [ "btrfs" ];
      devices =
        lib.recursiveUpdate
          ((import ./disk.nix { inherit lib; }).layout {
            device = "/dev/vda";
            encrypted = cfg.passphrase != null;
            passphrase = lib.mapNullable toString cfg.passphrase;
            imageSize = cfg.size;
          })
          {
            disk.doma.postMountHook = ''
              mkdir -p /mnt/persistent/doma/accounts
              echo ${lib.escapeShellArg cfg.password} |
                ${lib.getExe config.disko.imageBuilder.pkgs.mkpasswd} --stdin --method=yescrypt \
                > /mnt/persistent/doma/accounts/${config.doma.owner}.hash
              chmod 600 /mnt/persistent/doma/accounts/${config.doma.owner}.hash
            '';
          };
    };
  };
}
