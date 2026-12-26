# How a disk is laid out. One Btrfs file system holds everything but the kernels, so no part can fill up while another has
# room, and keeping a folder can share its data with the root it comes from.
{ lib }:
rec {
  # The name of the opened encrypted partition.
  opened = "/dev/mapper/doma";

  # A subvolume for everything that has a life of its own (docs/ARCHITECTURE.md, "What survives a restart").
  subvolumes = {
    # Empty at every boot.
    root = {
      place = "/";
      options = common;
    };
    nix = {
      place = "/nix";
      options = common;
    };
    persistent = {
      place = "/persistent";
      options = common;
    };
    # Previous roots, each a subvolume in this one, because Btrfs can rename a subvolume into another subvolume only.
    # Nothing in them can be run or changed by accident. The folder helper makes a writable view for itself.
    old-roots = {
      place = "/run/doma/old-roots";
      options = common ++ [
        "ro"
        "nosuid"
        "nodev"
        "noexec"
      ];
    };
  };
  common = [
    "noatime"
    "compress=zstd:1"
  ];

  # The mounts of a running system. `file-system` is where the Btrfs is, `boot` the partition with the kernels, if any.
  mounts =
    { file-system, boot }:
    lib.mapAttrs' (
      name:
      { place, options }:
      lib.nameValuePair place {
        device = file-system;
        fsType = "btrfs";
        options = [ "subvol=${name}" ] ++ options;
        # Accounts and system state are set up before the system itself starts.
        neededForBoot = name != "old-roots";
      }
    ) subvolumes
    // lib.optionalAttrs (boot != null) {
      "/boot" = {
        device = boot;
        fsType = "vfat";
        options = bootOptions;
      };
    };
  bootOptions = [
    "fmask=0077"
    "dmask=0077"
  ];

  # The same as a layout for disko, which partitions and formats. `device` is a whole disk.
  layout =
    {
      device,
      encrypted,
      # A file with the passphrase. It is read once and stays out of the system.
      passphrase ? null,
      imageSize ? "8G",
    }:
    let
      file-system = {
        type = "btrfs";
        extraArgs = [ "-f" ];
        subvolumes = lib.mapAttrs (
          name:
          { place, options }:
          # An installer has no use for previous roots. The system mounts them itself.
          lib.optionalAttrs (name != "old-roots") {
            mountpoint = place;
            mountOptions = options;
          }
        ) subvolumes;
      };
    in
    {
      disk.doma = {
        type = "disk";
        inherit device imageSize;
        content = {
          type = "gpt";
          partitions = {
            boot = {
              priority = 1;
              size = "1G";
              type = "EF00";
              content = {
                type = "filesystem";
                format = "vfat";
                mountpoint = "/boot";
                mountOptions = bootOptions;
              };
            };
            system = {
              size = "100%";
              content =
                if encrypted then
                  {
                    type = "luks";
                    name = "doma";
                    passwordFile = passphrase;
                    settings.allowDiscards = true;
                    content = file-system;
                  }
                else
                  file-system;
            };
          };
        };
      };
    };
}
