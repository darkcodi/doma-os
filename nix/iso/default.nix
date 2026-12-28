# A drive to start Doma from: a live desktop, the installer, and what an installation needs (docs/INSTALLER.md).
#
# `system.build.domaImage` is a folder with
#
#   doma.iso     the image without anything of the owner's in it
#   image.json   what is on it, for `crates/installer/src/image.rs`, which adds the profile and the files that go along
#   bin          the programs for that
#   target       lightweight images only: every path that an installation needs, and
#   live         those that are on the image already. The rest is downloaded on the other computer
#
# Nothing of the owner's goes through Nix beyond the setup itself: every program can read what is in the store.
{
  config,
  lib,
  pkgs,
  modulesPath,
  ...
}:
let
  cfg = config.doma.image;

  # The system that gets installed, for hardware that nobody knows yet. Two of them, because the parts that differ are the
  # ones that every computer has its own of. One also opens a password, which takes programs of its own.
  # Each has its set of apps in it, and what puts another set together (`../modules/apps.nix`).
  targets = [
    (cfg.targetFor {
      hardware = {
        firmware = true;
        microcode = "intel";
        disk = [
          {
            device = "/dev/disk/by-partlabel/disk-doma-system";
            encrypted = true;
          }
        ];
      };
    })
    (cfg.targetFor {
      private = true;
      hardware = {
        firmware = false;
        microcode = "amd";
        disk = [
          {
            device = "/dev/disk/by-partlabel/disk-doma-system";
            encrypted = false;
          }
        ];
      };
    })
  ];
  target = lib.head targets;

  # What puts those parts together. Everything that one of them is built from is there with it. Whatever takes a compiler
  # is a package, and those are the same on every computer.
  inputsOf =
    thing:
    lib.optionals (thing ? inputDerivation && !(thing.stdenv.hasCC or false)) (
      [ thing.inputDerivation ]
      # Folders of links, such as the one with all programs. `inputDerivation` doesn't see into their lists.
      ++ lib.concatMap (one: one.paths or [ ]) (thing.chosenOutputs or [ ])
    );
  toolsOf =
    system:
    lib.concatMap inputsOf (
      [
        system.system.build.toplevel
        system.system.build.etc
        system.system.build.initialRamdisk
        system.system.build.modulesClosure
        system.system.path
        system.system.modulesTree
        system.hardware.firmware
        # Whoever installs it can choose another keyboard, and the console has its keys, too.
        system.console.keyMap
      ]
      ++ map (file: file.source) (lib.attrValues system.environment.etc)
      ++ map (file: file.source) (
        lib.filter (file: file.source or null != null) (lib.attrValues system.boot.initrd.systemd.contents)
      )
    )
    ++ lib.concatMap inputsOf system.boot.initrd.systemd.storePaths;

  disko = import ./disko-tools.nix { inherit lib pkgs; } cfg.disko;

  needed =
    map (system: system.system.build.toplevel) targets
    ++ lib.concatMap toolsOf targets
    ++ [
      pkgs.stdenvNoCC
      pkgs.makeWrapper
      pkgs.shellcheck-minimal
      # Makes the keys of the console from a keyboard layout.
      pkgs.ckbcomp
      # The boot menu is written with it, and so are its entries.
      pkgs.systemd
      # Whichever of the two a processor wants.
      pkgs.microcode-amd
      pkgs.microcode-intel
    ];
  closure = paths: "${pkgs.closureInfo { rootPaths = paths; }}";
in
{
  imports = [
    (modulesPath + "/installer/cd-dvd/iso-image.nix")
    ./live.nix
    ./memory.nix
  ];

  options.doma.image = {
    lightweight = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Leaves out what a package cache has. The other computer downloads it.";
    };
    targetFor = lib.mkOption {
      type = lib.types.functionTo lib.types.raw;
      description = "The settings of the system to install, for hardware settings. With `private`, it opens a password.";
    };
    disko = lib.mkOption {
      type = lib.types.raw;
      description = "disko: its source, its program and the packages it takes (`disko.nix`).";
    };
  };

  config = {
    isoImage = {
      volumeID = "DOMA";
      appendToMenuLabel = "";
      makeEfiBootable = true;
      makeUsbBootable = true;
      # The boot menu of an installed computer needs UEFI, so a computer without it couldn't start Doma afterwards.
      makeBiosBootable = false;
      # The tools for disko are small. A lightweight image can partition a disk before it has downloaded anything.
      storeContents = disko ++ lib.optionals (!cfg.lightweight) needed;
      # Highest compression that still reads as fast as any other.
      squashfsCompression = lib.mkDefault "zstd -Xcompression-level 19";
      grubTheme = config.doma.build.splash.menu;
      efiSplashImage = "${config.doma.build.splash.menu}/ground.png";
    };
    image.baseName = lib.mkForce "doma";

    # The apps of a lightweight image come with the installation (`crates/installer/src/try_apps.rs`). Until then, the live desktop
    # has their names, so that nothing in it calls them missing. (`../modules/apps.nix` has a `mkForce` for this place already.)
    environment.etc."profiles/per-user/${config.doma.owner}".source = lib.mkIf cfg.lightweight (
      lib.mkOverride 40 (
        pkgs.writeTextDir "doma/apps.json" "${builtins.toJSON target.doma.apps.set.names}\n"
      )
    );

    system.build.domaImage = pkgs.runCommand "doma-image" { nativeBuildInputs = [ pkgs.jq ]; } (
      ''
        mkdir -p $out/bin
        ln -s ${config.system.build.isoImage}/iso/doma.iso $out/doma.iso
        ln -s ${pkgs.libisoburn}/bin/xorriso ${pkgs.zstd}/bin/zstd ${config.nix.package}/bin/nix-store $out/bin/
        jq --null-input \
          --arg platform ${pkgs.stdenv.hostPlatform.system} \
          --argjson caches ${
            lib.escapeShellArg (
              builtins.toJSON (
                [ "https://cache.nixos.org" ] ++ map (cache: cache.url) config.doma.setup.nix.caches
              )
            )
          } \
          --argjson bytes "$(cat ${closure [ target.system.build.toplevel ]}/total-nar-size)" \
          '{platform: $platform, "system-bytes": $bytes, caches: $caches}' > $out/image.json
      ''
      + lib.optionalString cfg.lightweight ''
        ln -s ${closure needed}/registration $out/target
        ln -s ${closure config.isoImage.storeContents}/store-paths $out/live
      ''
    );
  };
}
