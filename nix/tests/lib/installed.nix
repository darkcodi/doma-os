# A computer as the installer leaves it: a system that was made from a profile, on a disk of its own with a boot menu, and
# able to make its next version by itself and without a network. For tests that build and switch.
#
# Returns the module for the machine that runs it. `computer` is its name, in the profile and in the network. `apps` are the
# ones that can be installed there. Real ones come from the package cache, and a test has no network, so they are on the
# disk already. What is put together from them isn't.
{
  inputs,
  pkgs,
  desktop,
  apps,
  computer ? "vm",
  # Those that are installed in the version it starts with.
  installedApps ? [ ],
  # The commit that the profile says its nixpkgs is from. The content stays the one of this repository.
  revision ? null,
  # Only for the version it starts with.
  more ? { },
  # For all versions: a folder like `build`, and the modules that it adds.
  build ? "nix/tests/lib/build",
  modules ? [ ],
}:
let
  inherit (inputs.nixpkgs) lib;

  setup = lib.recursiveUpdate (lib.importJSON ../../checks/setup.json) {
    name = "Installed";
    software.apps = installedApps;
  };
  hardware = {
    platform = pkgs.stdenv.hostPlatform.system;
    firmware = false;
    microcode = null;
    kernel-modules = [ ];
    initrd-modules = [
      "virtio_blk"
      "virtio_pci"
    ];
    graphics = [ "virtio_gpu" ];
    disk = [
      {
        device = "/dev/disk/by-partlabel/disk-doma-system";
        encrypted = false;
      }
    ];
    display = [ ];
  };

  lock = builtins.fromJSON (
    import ../../lock.nix {
      inherit lib;
      inherit (inputs) self;
      through = build;
    }
  );

  systemWith =
    changes: more:
    let
      whole = lib.recursiveUpdate setup changes;
      json = name: value: builtins.toFile name (builtins.toJSON value);
    in
    (lib.nixosSystem {
      system = null;
      modules = [
        inputs.self.nixosModules.default
        (import ./in-a-test.nix { inherit desktop; })
        {
          doma = {
            setup = whole;
            inherit computer;
            inherit hardware;
            files = name: throw "This profile has no file named ${name}.";
            recorded = {
              "setup.json" = json "setup.json" whole;
              "hardware.json" = json "hardware.json" {
                inherit computer hardware;
              };
              "flake.lock" = json "flake.lock" (
                lib.recursiveUpdate lock (
                  lib.optionalAttrs (revision != null) { nodes.nixpkgs.locked.rev = revision; }
                )
              );
            };
          };
          system.stateVersion = "26.11";
        }
        more
      ]
      ++ modules;
    }).config;

  # Putting a version together takes tools that no running system has. They are taken from the plan of another version, with
  # another app and another service, so nothing that the test builds is there already.
  other = systemWith {
    software.apps = [ "hello" ];
    services.bluetooth = true;
  } { };
  tools =
    map (thing: thing.inputDerivation) (
      [
        other.system.build.toplevel
        other.system.build.etc
        other.system.path
      ]
      ++ lib.filter (source: source ? inputDerivation) (
        map (file: file.source) (lib.attrValues other.environment.etc)
      )
    )
    # Its plan hides what the packages are put together from. That includes their manuals, although no system shows them.
    ++ lib.concatMap (
      package: map (output: package.${output}) (package.meta.outputsToInstall or [ "out" ])
    ) other.environment.systemPackages;

  installed = systemWith { } {
    imports = [ more ];
    system.extraDependencies = tools ++ lib.concatMap (name: pkgs.${name}.all) apps;
    doma.virtual.size = "24G";
  };
in
{
  imports = [ ./whole-disk.nix ];
  virtualisation = {
    # Working out a version takes nearly 1 GiB.
    memorySize = lib.mkForce 3072;
    # The system of this module never runs. It is the one on the disk that does, and NixOS insists on this for both.
    fileSystems = lib.mkOverride 40 {
      "/" = {
        device = "none";
        fsType = "tmpfs";
      };
    };
  };
  system.build = {
    diskoImages = lib.mkForce installed.system.build.diskoImages;
    # The version it starts with.
    installed = installed.system.build.toplevel;
  };
}
