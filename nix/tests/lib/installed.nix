# A computer as the installer leaves it: a system that was made from a profile, on a disk of its own with a boot menu.
# It builds no system itself: whatever version a test goes to is finished, and on the disk already (`versions` and `next`).
#
# Returns the module for the machine that runs it. `computer` is its name, in the profile and in the network. `apps` are the
# ones that can be installed there. Real ones come from the package cache, and a test has no network, so they are on the
# disk already. What is put together from them isn't.
{
  inputs,
  pkgs,
  desktop,
  apps ? [ ],
  # Versions that are on the disk and finished, by name: what is different in the profile of each. A test finds their systems in
  # `system.build.versions`.
  versions ? { },
  computer ? "vm",
  # Those that are installed in the version it starts with.
  installedApps ? [ ],
  # What else is different in the profile, such as a service.
  settings ? { },
  # For all versions: modules that a test adds.
  modules ? [ ],
  # The Doma that it starts with: its flake, what a test adds to its modules, the lock file of a system that is made with it,
  # and what it is called in the profile. Without one, it is this source.
  build ? null,
  # Another Doma that the test leads to, like `build`. Its version is finished, too, and is called `next`.
  next ? null,
}:
let
  inherit (inputs.nixpkgs) lib;

  own =
    if build != null then
      build
    else
      {
        flake = inputs.self;
        modules = [ (import ./in-a-test.nix { inherit desktop; }) ];
        lock = import ../../lock.nix {
          inherit lib;
          inherit (inputs) self;
          through = "nix/tests/lib/build";
        };
        name = "1.0";
      };

  setup = lib.recursiveUpdate (lib.recursiveUpdate (lib.importJSON ../../checks/setup.json) {
    name = "Installed";
    software.apps = installedApps;
  }) settings;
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

  systemWith =
    build: changes: more:
    let
      lock = builtins.fromJSON build.lock;
      whole = lib.recursiveUpdate (setup // { build = build.name; }) changes;
      json = name: value: builtins.toFile name (builtins.toJSON value);
    in
    (build.flake.inputs.nixpkgs.lib.nixosSystem {
      system = null;
      modules = [
        build.flake.nixosModules.default
      ]
      ++ build.modules
      ++ [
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
              "flake.lock" = json "flake.lock" lock;
            };
          };
          system.stateVersion = "26.11";
        }
        more
      ]
      ++ modules
      # NixOS can't switch while the services of the greeter end. They would stay for ten seconds after somebody has signed in.
      ++ [ { services.logind.settings.Login.UserStopDelaySec = "1s"; } ];
    }).config;

  finished = lib.mapAttrs (_: version: version.system.build.toplevel) (
    lib.mapAttrs (_: changes: systemWith own changes { }) versions
    // lib.optionalAttrs (next != null) { next = systemWith next { } { }; }
  );

  installed = systemWith own { } {
    system.extraDependencies = lib.attrValues finished ++ lib.concatMap (name: pkgs.${name}.all) apps;
    doma.virtual.size = "24G";
  };
in
{
  imports = [ ./whole-disk.nix ];
  virtualisation = {
    # Working out a set of apps takes nearly 1 GiB.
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
    versions = finished;
  };
}
