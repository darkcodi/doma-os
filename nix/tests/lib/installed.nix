# A computer as the installer leaves it: a system that was made from a profile, on a disk of its own with a boot menu, and
# able to make its next version by itself and without a network. A test that only goes to versions that are finished says so with
# `builds = false`, and takes much less.
#
# Returns the module for the machine that runs it. `computer` is its name, in the profile and in the network. `apps` are the
# ones that can be installed there. Real ones come from the package cache, and a test has no network, so they are on the
# disk already. What is put together from them isn't.
{
  inputs,
  pkgs,
  desktop,
  apps ? [ ],
  # Whether it can make its next version. Sets of apps don't need that: every system brings the tools for those.
  builds ? true,
  # Versions that are on the disk and finished, by name: what is different in the profile of each. A test finds their systems in
  # `system.build.versions`.
  versions ? { },
  computer ? "vm",
  # Those that are installed in the version it starts with.
  installedApps ? [ ],
  # What else is different in the profile, such as a service.
  settings ? { },
  # Only for the version it starts with.
  more ? { },
  # For all versions: modules that a test adds.
  modules ? [ ],
  # The Doma that it starts with: its flake, what a test adds to its modules, the lock file of a system that is made with it,
  # and what it is called in the profile. Without one, it is this source.
  build ? null,
  # Another Doma that the test leads to, like `build`. Its version is finished, too, and is called `next`.
  next ? null,
  # The name of another computer whose place this one takes: with a setup from a repository, it gets that name, too. Its start
  # and whatever else has the name in it are on the disk already, because they take more tools than any other change.
  takesThePlaceOf ? null,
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
      ++ lib.optional (!builds) { services.logind.settings.Login.UserStopDelaySec = "1s"; };
    }).config;

  # Putting a version together takes tools that no running system has. They are taken from the plan of another version, with
  # another app and another service, so nothing that the test builds is there already.
  other =
    build:
    systemWith build {
      software.apps = [ "hello" ];
      services.bluetooth = true;
    } { };
  toolsOf =
    other:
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
    ) (other.environment.systemPackages ++ aroundCups other);

  # The same for the folder that CUPS has its programs in. Every driver for a printer leads to a new one.
  aroundCups =
    other:
    lib.optionals other.services.printing.enable (
      with pkgs;
      [
        libcupsfilters
        cups-filters
        ghostscript
      ]
    );

  finished = lib.mapAttrs (_: version: version.system.build.toplevel) (
    lib.mapAttrs (_: changes: systemWith own changes { }) versions
    // lib.optionalAttrs (next != null) { next = systemWith next { } { }; }
  );

  inItsPlace = systemWith own { } { doma.computer = lib.mkForce takesThePlaceOf; };

  installed = systemWith own { } {
    imports = [ more ];
    system.extraDependencies =
      lib.optionals builds (toolsOf (other own))
      ++ lib.attrValues finished
      ++ lib.optionals (takesThePlaceOf != null) (
        toolsOf inItsPlace ++ [ inItsPlace.system.build.toplevel ]
      )
      ++ lib.concatMap (name: pkgs.${name}.all) apps;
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
    versions = finished;
  };
}
