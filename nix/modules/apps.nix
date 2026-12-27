# The apps of the profile (docs/ARCHITECTURE.md). Those that need a part of the system are in it (`setup.nix`). All others are
# in a set of their own beside it: one folder of links, which the profile service makes anew for each change and without root.
# Every session looks for programs and apps in /etc/profiles/per-user/<owner>, and that leads to the set that counts.
#
# `nixpkgs` is the source that the system is made from.
{ nixpkgs }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) owner setup;
  cfg = config.doma.apps;
  folder = "/nix/var/nix/profiles/per-user/${owner}";

  # Both go into the store by themselves. As a part of Doma's source, they would be others with each of its commits. Then every
  # new version of Doma would seem to need new sets.
  makerFolder = builtins.path {
    path = ../app-set;
    name = "doma-app-set";
  };
  needsSystem = builtins.path {
    path = ../../crates/profile/src/needs-system.txt;
    name = "needs-system.txt";
  };
  # What makes a set that fits this system, for the names of all apps: a file of its own, for the profile service.
  maker = builtins.toFile "make-apps.nix" ''
    import ${makerFolder} {
      nixpkgs = ${nixpkgs};
      platform = ${builtins.toJSON pkgs.stdenv.hostPlatform.system};
      needsSystem = ${needsSystem};
    }
  '';
  # With the maker itself, so that it is the same set in any case, also for a build of Doma that changes nixpkgs for the system.
  make = import maker;
in
{
  options.doma.apps = {
    set = lib.mkOption {
      type = lib.types.package;
      readOnly = true;
      description = "The set of apps for the profile, the same one that `<system>/doma/make-apps.nix` leads to.";
    };
    inside = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Whether the system brings its set along, as `<system>/doma/apps`. It is the one that a new computer begins with.
        Otherwise, whoever builds the system makes the set as well.
      '';
    };
    fixed = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Whether the apps stay as they are, because nothing can be built here: in a preview and in a live system.";
    };
  };

  config = lib.mkMerge [
    {
      doma.apps.set = make { apps = builtins.toJSON setup.software.apps; };
      doma.recorded = {
        "needs-system.txt" = needsSystem;
        apps = lib.mkIf (cfg.inside || cfg.fixed) cfg.set;
      };
      # Plugins for sound are only looked for in the system, unless this says where else.
      environment.sessionVariables.LV2_PATH = [ "$HOME/.lv2" ];
      environment.profileRelativeSessionVariables.LV2_PATH = [ "/lib/lv2" ];
    }

    (lib.mkIf cfg.fixed {
      doma.recorded.apps-fixed = builtins.toFile "apps-fixed" "";
      environment.etc."profiles/per-user/${owner}".source = cfg.set;
    })

    (lib.mkIf (!cfg.fixed) {
      doma.recorded."make-apps.nix" = maker;
      environment.etc."profiles/per-user/${owner}".source = "${folder}/profile";
      systemd.tmpfiles.settings.doma-apps = {
        # The owner's profile service moves the link. Nix keeps whatever a link in here leads to.
        ${folder}.d = {
          user = owner;
          group = "users";
          mode = "0755";
        };
        # Only if nothing is there yet.
        "${folder}/profile" = lib.mkIf cfg.inside { L.argument = "${cfg.set}"; };
      };
      # The tools that put a set together, for the next one. That has to work without a network.
      system.extraDependencies = [ (make { }).inputDerivation ];
    })
  ];
}
