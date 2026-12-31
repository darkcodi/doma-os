# What this repository offers to Nix. `flake.nix` holds only the inputs.
{
  inputs,
  archives ? if builtins.pathExists ./archives.json then ./archives.json else null,
  # Only older sources and the app-patch pilot name packages in the Nix cache.
  listed ?
    if builtins.pathExists ./programs.json then
      builtins.fromJSON (builtins.readFile ./programs.json)
    else
      { },
}:
let
  inherit (inputs.nixpkgs) lib;

  forEach = lib.genAttrs [
    "x86_64-linux"
    "aarch64-linux"
  ];
  # What Doma's programs are made with, whatever the profile has.
  own = lib.genAttrs [ "nixpkgs" "crane" ] (import ./own.nix { inherit inputs; });
  pkgsFor = forEach (
    system:
    # Most of the time both are the same, and then one is enough.
    if own.nixpkgs == inputs.nixpkgs.outPath then
      inputs.nixpkgs.legacyPackages.${system}
    else
      import own.nixpkgs {
        inherit system;
        config = { };
        overlays = [ ];
      }
  );
  # From this source alone. The tools for working on Doma come from here, or nobody could make the list for a source with a new program.
  sourceFor = forEach (
    system:
    import ./package.nix {
      pkgs = pkgsFor.${system};
      inherit (own) crane;
    }
  );
  buildFor = forEach (
    system:
    let
      pkgs = pkgsFor.${system};
      inherit (own) crane;
      current = sourceFor.${system};
    in
    if
      archives != null && system != "x86_64-linux" && ((lib.importJSON archives).format or null) == 2
    then
      throw "Doma's Cargo programs need an x86-64 Linux computer."
    else if archives == null || system != "x86_64-linux" then
      current
    else
      import ./archives {
        inherit current pkgs crane;
        listed = listed.${system} or null;
        manifestFile = archives;
      }
  );

  # Everything that makes a NixOS system a Doma system.
  module = import ./modules {
    inherit inputs own listed;
    builds = buildFor;
  };
  # The platform is one of the settings.
  nixosSystem =
    modules:
    lib.nixosSystem {
      system = null;
      modules = [ module ] ++ modules;
    };

  readFolder = import ./from-folder.nix { inherit lib; };
  # What the profile service, the activation helper and the installer evaluate: the systems for a folder with
  # a checked profile as JSON.
  fromFolder = fromFolderWith [ ];
  # The same for a Doma build of one's own that brings modules, such as the one that tests go back and forth with.
  fromFolderWith =
    modules: folder:
    let
      read = readFolder folder;
      # A Folder flake never uses a release's archives, even if the worktree
      # still has that list. Everything including the generators uses these inputs.
      selected = lib.optional read.localBuild {
        doma.build = lib.mkForce (
          import ./archives/complete.nix {
            inherit folder;
            pkgs = pkgsFor.${read.platform};
            inherit (own) crane;
          }
        );
      };
      # For something else than a computer that has been set up already.
      other =
        extra:
        nixosSystem (
          [
            read.settings
            extra
            { nixpkgs.hostPlatform = lib.mkDefault read.platform; }
          ]
          ++ selected
          ++ modules
        );
      # A drive to start from (nix/iso). A lightweight one leaves out the apps, which come with the installation.
      image =
        lightweight:
        other {
          imports = [ ./iso ];
          doma.setup = lib.mkIf lightweight (
            lib.mkForce (lib.recursiveUpdate read.settings.doma.setup { software.apps = [ ]; })
          );
          doma.image = {
            inherit lightweight;
            targetFor =
              {
                hardware,
                private ? false,
              }:
              (nixosSystem (
                [
                  read.settings
                  {
                    doma.owner = lib.mkIf (!read.settings.doma.setup ? account) "visitor";
                    doma.computer = "doma";
                    doma.hardware = {
                      inherit (read) platform;
                      kernel-modules = [ ];
                      initrd-modules = [ ];
                      graphics = [ ];
                      display = [ ];
                    }
                    // hardware;
                  }
                ]
                # What the profile on an image never has, and the owner's own can bring: the password of a Wi-Fi network.
                ++ lib.optional private {
                  doma.setup = lib.mkForce (
                    read.settings.doma.setup
                    // {
                      wifi = read.settings.doma.setup.wifi or [ ] ++ [
                        {
                          name = "Sample";
                          password = "sample";
                        }
                      ];
                    }
                  );
                  doma.passwords = lib.mkForce {
                    list = {
                      identity = "/persistent/sample";
                      secrets.sample = "sample.age";
                    };
                    file = name: builtins.toFile name "";
                  };
                }
                ++ selected
                ++ modules
              )).config;
            disko = import ./iso/disko.nix {
              source = inputs.disko;
              program = inputs.disko.packages.${read.platform}.disko;
              nixpkgs = inputs.nixpkgs.outPath;
            };
          };
        };
    in
    {
      nixosConfigurations = {
        doma = nixosSystem (
          [
            read.settings
            read.computer
          ]
          ++ selected
          ++ modules
        );
      }
      // lib.mapAttrs (_: image) {
        installer = false;
        installer-lightweight = true;
      };
    };

  # The example computer, for a machine that runs it.
  exampleFor =
    system: machine:
    nixosSystem [
      ./example.nix
      machine
      { nixpkgs.hostPlatform = system; }
    ];

  # Only the list itself says that. Nix wants to know it before it opens the shell for working on Doma, where the list can still be that
  # of an older source.
  shipsTry =
    system:
    let
      list = if archives == null then { } else lib.importJSON archives;
    in
    system == "x86_64-linux" && ((list.format or null) != 2 || list.programs ? doma-try);
  # Try Doma for this image, a folder with `doma.iso`.
  tryDoma =
    system: program: image:
    import ./try {
      pkgs = pkgsFor.${system};
      inherit (buildFor.${system}.doma) version;
      inherit image program;
    };

  # The tests in `nix/tests`, for the example or for another computer.
  vmTestsFor =
    system: computer:
    import ./vm-tests.nix {
      inherit inputs module computer;
      pkgs = pkgsFor.${system};
      package = buildFor.${system}.doma-system;
      desktop = buildFor.${system}.doma-quick;
      tests = buildFor.${system}.vm-tests;
    };
in
{
  lib = {
    inherit fromFolder fromFolderWith;
    disk = import ./disk.nix { inherit lib; };

    # The test `name` in `nix/tests`, with the setup in a folder instead of the example.
    vmTest =
      {
        system,
        folder,
        name,
      }:
      (vmTestsFor system {
        imports = [ (readFolder (/. + folder)).settings ];
        doma.computer = "vm";
      }).${"vm-${name}"};
  };

  nixosModules.default = module;

  packages = forEach (
    system:
    let
      build = buildFor.${system};
      pkgs = pkgsFor.${system};
    in
    # By the names in the source, for the same reason.
    lib.mapAttrs (name: _: build.programs.${name}) sourceFor.${system}.programs
    // {
      inherit (build) doma doma-quick doma-system;
      boot-menu = build.bootMenu.program;
      default = build.doma;
      deps-release = build.releaseDeps;
      deps-dev = build.devDeps;
      build-server-tools = import ./build-tools.nix {
        inherit system;
        inherit (own) nixpkgs crane;
      };

      # A list of everything that a computer with Doma needs and that takes a compiler, for `nix/programs.sh`. If only one of
      # them is missing there, every computer downloads a compiler for it. So none of them depends on the packages of a
      # profile, and whatever else a system takes from Doma is at cache.nixos.org or needs no compiler. (NixOS itself always
      # makes two starters for Perl on the spot, and gets gcc for them.)
      finished = pkgs.writeText "doma-finished" (toString build.finished);

      # What the machine of **Open in VM** is made of, for its test: `DOMA_VM_GUEST=$(nix build --print-out-paths --no-link .#vm-guest)`.
      vm-guest = import ./vm-guest { inherit pkgs; };

      # A machine to look around in: `nix run .#vm`. The account is amber, and so is the password. Its disk is the file
      # doma.qcow2 in the folder it is started from.
      vm = (exampleFor system ./vm.nix).config.system.build.vm;
      # A whole disk with a boot menu, for other virtual machines.
      vm-image = (exampleFor system ./image.nix).config.system.build.diskoImages;
      # A drive to start from, with the desktop in nix/starter: doma.iso (docs/INSTALLER.md, "Making an image").
      image = import ./iso/from-source.nix {
        inherit inputs pkgs;
        desktop = build.doma;
        folder = ./starter;
        # Only the release image has to fit in a GitHub download. Keep faster zstd for a drive
        # made from someone's own profile. The x86 filter helps compress executable code.
        modules = lib.optional (system == "x86_64-linux") (
          { options, ... }:
          {
            config = lib.optionalAttrs (options ? isoImage) {
              isoImage.squashfsCompression = "xz -Xdict-size 100% -Xbcj x86";
            };
          }
        );
      };
    }
    # The same Doma for whoever has another Linux: a small app that downloads this image and starts it (docs/INSTALLER.md,
    # "Without a USB drive"). It knows the checksum of the image, so that is made first.
    // lib.optionalAttrs (shipsTry system) {
      try-doma = tryDoma system build.try inputs.self.packages.${system}.image;
    }
  );

  # `nix run .#check` in the folder of the source does the same as `nix flake check`. It takes one check
  # after the other, each in a Nix of its own. A single Nix holds on to every system that it has worked out, and all of
  # them together are more than 16 GB. `check-release` has the VM tests of an x.y.0 at the end, three at a time
  # (`side-by-side.sh`). Options go to `nix build`.
  apps = forEach (
    system:
    let
      names = lib.remove "finished-programs" (lib.attrNames inputs.self.checks.${system});
      # VM tests run only for an x.y.0 (docs/DEVELOPMENT.md, "Preparing a release locally"). A patch has its version only
      # in the list of programs.
      inherit (buildFor.${system}) artifacts;
      isPatch = !lib.hasSuffix ".0" artifacts.version;
      sorted = lib.partition (lib.hasPrefix "vm-") names;
      release = if artifacts == null || builtins.pathExists ./programs.json then null else sorted.wrong;
      releaseNote =
        if isPatch then
          "Doma ${artifacts.version} is a patch, so no VM test runs."
        else
          "Doma ${artifacts.version} is an x.y.0, so all ${toString (lib.length sorted.right)} VM tests run at the end, three at a time.";
      runner = description: note: checks: inMachines: {
        type = "app";
        meta = { inherit description; };
        program = lib.getExe (
          pkgsFor.${system}.writeShellApplication {
            name = "doma-check";
            text =
              if checks == null then
                ''
                  echo "Release checks need a complete nix/archives.json in place of nix/programs.json." >&2
                  exit 1
                ''
              else
                lib.optionalString (note != null) "echo ${lib.escapeShellArg note}\n"
                # Nix hears Ctrl+C itself and ends as after any other mistake. Without this, the next check would begin.
                + lib.optionalString (inMachines != [ ]) "trap 'exit 130' INT\n"
                + ''
                  failed=()
                  for name in ${lib.escapeShellArgs (checks ++ [ "finished-programs" ])}; do
                    echo "== $name"
                    nix --extra-experimental-features "nix-command flakes" build --no-link --print-build-logs "$@" \
                      ".#checks.${system}.$name" || failed+=("$name")
                  done
                ''
                + lib.optionalString (inMachines != [ ]) ''
                  DOMA_FAILED=$(mktemp)
                  export DOMA_FAILED
                  ${lib.getExe pkgsFor.${system}.bash} ${./side-by-side.sh} 3 ${lib.escapeShellArgs inMachines} -- \
                    nix --extra-experimental-features "nix-command flakes" build --no-link --print-build-logs "$@" \
                    ".#checks.${system}.{}" || mapfile -t -O "''${#failed[@]}" failed < "$DOMA_FAILED"
                  rm "$DOMA_FAILED"
                ''
                + ''
                  if [ "''${failed[*]}" = finished-programs ]; then
                    echo "Every other check passed. This one only has to pass before main is pushed." >&2
                    exit 1
                  fi
                  if [ ''${#failed[@]} -gt 0 ]; then
                    echo "These checks failed: ''${failed[*]}" >&2
                    exit 1
                  fi
                  echo "Every check passed."
                '';
          }
        );
      };
    in
    {
      check = runner "Runs every check of Doma" null names [ ];
      check-release = runner "Runs the checks for a release of Doma" releaseNote release (
        lib.optionals (release != null && !isPatch) sorted.right
      );
    }
  );

  # What has to hold before a change to Doma is good.
  checks = forEach (
    system:
    buildFor.${system}.checks
    // vmTestsFor system ./example.nix
    // {
      settings = import ./checks/settings.nix {
        listing =
          listed:
          (
            (import ./. {
              inherit inputs listed;
              archives = null;
            }).lib.fromFolder
              ./checks/folders/amber
          ).nixosConfigurations.doma.config;
        pkgs = pkgsFor.${system};
        inherit nixosSystem fromFolder;
        inherit (buildFor.${system}) finished onDemand;
        inherit (buildFor.${system}.common) src;
        # What the programs are for a profile with other packages. That takes no second nixpkgs: it only counts that it is
        # a different one, and that nothing is taken from it.
        finishedElsewhere =
          (import ./. {
            inherit archives;
            inputs = inputs // {
              nixpkgs = {
                inherit (inputs.nixpkgs) lib;
                outPath = "/another/nixpkgs";
                narHash = "another";
                legacyPackages = throw "Doma's programs take something from the nixpkgs of the profile.";
              };
            };
          }).packages.${system}.finished;
      };
      dbus = import ./checks/dbus.nix {
        pkgs = pkgsFor.${system};
        inherit fromFolderWith;
      };
      build-server = import ./checks/build-server.nix {
        pkgs = pkgsFor.${system};
        tools = inputs.self.packages.${system}.build-server-tools;
        launcher = buildFor.${system}.programs.doma-build-server;
        inherit (inputs.self.devShells.${system}.default) shellHook;
      };
      app-set = import ./checks/app-set.nix {
        pkgs = pkgsFor.${system};
        nixpkgs = inputs.nixpkgs.outPath;
      };
      units = import ./checks/units.nix {
        pkgs = pkgsFor.${system};
        inherit fromFolderWith;
      };
      whole-store = import ./checks/store.nix {
        pkgs = pkgsFor.${system};
        unit =
          (fromFolder ./checks/folders/amber)
          .nixosConfigurations.doma.config.systemd.services.doma-whole-store;
      };
      finished-programs = import ./checks/programs.nix {
        pkgs = pkgsFor.${system};
        inherit (buildFor.${system}) finished artifacts;
        listed = listed.${system} or null;
      };
      program-archives = import ./checks/program-archives.nix { pkgs = pkgsFor.${system}; };
      printer-models = import ./checks/printer-models.nix { pkgs = pkgsFor.${system}; };
      firmware = import ./checks/firmware.nix {
        pkgs = pkgsFor.${system};
        inherit (pkgsFor.${system}.linuxPackages) kernel;
      };
      firmware-latest = import ./checks/firmware.nix {
        pkgs = pkgsFor.${system};
        inherit (pkgsFor.${system}.linuxPackages_latest) kernel;
      };
      nix-formatting = pkgsFor.${system}.runCommand "doma-nix-formatting" { } ''
        find ${
          lib.fileset.toSource {
            root = ../.;
            fileset = lib.fileset.fileFilter (file: file.hasExt "nix") ../.;
          }
        } -name '*.nix' -exec ${lib.getExe pkgsFor.${system}.nixfmt} --check {} + && touch $out
      '';
      vm-installer-disks = import ../crates/installer/tests/vm/disks.nix {
        pkgs = pkgsFor.${system};
        inherit (inputs) disko;
        diskoPackage = inputs.disko.packages.${system}.disko;
        program = "${buildFor.${system}.virtual-disks}/bin/virtual_disks";
        tests = buildFor.${system}.vm-tests;
      };
    }
    // lib.optionalAttrs (system == "x86_64-linux") {
      # The packages of Try Doma, with a file that is no image.
      try-doma =
        tryDoma system
          (if shipsTry system then buildFor.${system}.try else buildFor.${system}.doma-quick.try)
          (
            pkgsFor.${system}.runCommand "no-image" { } "mkdir $out && head -c 5000 /dev/zero > $out/doma.iso"
          );
    }
  );

  devShells = forEach (system: {
    default = import ./shell.nix {
      pkgs = pkgsFor.${system};
      build = sourceFor.${system};
    };
  });

  # For `nix fmt`.
  formatter = forEach (system: pkgsFor.${system}.nixfmt-tree);
}
