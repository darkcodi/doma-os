# Starting the image from memory, out of another Linux and without a USB drive (docs/INSTALLER.md, "Without a USB drive").
#
# `start-from-linux.sh` on the image puts the whole image beside the first stage, as /doma.iso. That stage makes a drive of
# it, and everything after that is the same as with a real one.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  # As in the boot menu of the image.
  entry =
    choice: system:
    let
      file = folder: name: "/boot/${folder}/${name}";
    in
    {
      "${choice}Kernel" = file system.boot.kernelPackages.kernel system.system.boot.loader.kernelFile;
      "${choice}Initrd" = file system.system.build.initialRamdisk system.system.boot.loader.initrdFile;
      "${choice}Words" = toString (
        [
          "init=${system.system.build.toplevel}/init"
          # Otherwise, only half of the memory is there for the first stage.
          "initramfs_options=size=90%"
        ]
        ++ system.boot.kernelParams
      );
    };
in
{
  boot.initrd.systemd.services.doma-image-in-memory = {
    description = "Makes a drive of the image in memory";
    wantedBy = [ "initrd.target" ];
    before = [ "sysroot-iso.mount" ];
    after = [ "systemd-modules-load.service" ];
    unitConfig = {
      DefaultDependencies = false;
      ConditionPathExists = "/doma.iso";
    };
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
    };
    path = [ config.boot.initrd.systemd.package.util-linux ];
    # The file goes with the first stage, and stays in memory as long as it is in use.
    script = "losetup --read-only --find /doma.iso";
  };

  # A lightweight image needs the free space of a real drive for its download.
  isoImage.contents = lib.mkIf (!config.doma.image.lightweight) [
    {
      source = pkgs.replaceVars ./start-from-linux.sh (
        entry "try" config
        // entry "install" config.specialisation.install.configuration
        // {
          processor = pkgs.stdenv.hostPlatform.uname.processor;
        }
      );
      target = "/start-from-linux.sh";
    }
    # The same for Try Doma (apps/try).
    {
      source = pkgs.writeText "start-from-linux.toml" (
        lib.concatStrings (
          lib.mapAttrsToList
            (choice: system: ''
              [${choice}]
              kernel = ${builtins.toJSON (entry choice system)."${choice}Kernel"}
              initrd = ${builtins.toJSON (entry choice system)."${choice}Initrd"}
              words = ${builtins.toJSON (entry choice system)."${choice}Words"}
            '')
            {
              try = config;
              install = config.specialisation.install.configuration;
            }
        )
      );
      target = "/start-from-linux.toml";
    }
  ];
}
