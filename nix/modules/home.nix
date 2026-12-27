# Settings inside the home folder, through Home Manager.
#
# No setting of a profile needs it so far, and it takes its time whenever a version is worked out. So it only joins in for
# a Doma build that adds something here.
{
  config,
  lib,
  ...
}:
let
  inherit (config.doma) owner;
in
{
  options.doma.home = lib.mkOption {
    type = lib.types.listOf lib.types.raw;
    default = [ ];
    description = "Home Manager modules for the owner's home folder.";
  };

  config = lib.mkIf (config.doma.home != [ ]) {
    home-manager = {
      useGlobalPkgs = true;
      # Otherwise it would take the place that leads to the apps of the profile (`apps.nix`).
      useUserPackages = false;
      # A file the owner made stays, under another name.
      backupFileExtension = "before-doma";
      users.${owner} = {
        imports = config.doma.home;
        home.stateVersion = config.system.stateVersion;
      };
    };
    # On a computer, Home Manager installs its packages for the owner when it starts. Where nothing can be made, it can't.
    environment.systemPackages = lib.mkIf config.doma.apps.fixed [
      config.home-manager.users.${owner}.home.path
    ];
    # Otherwise it would write into folders that the kept ones then cover.
    systemd.services."home-manager-${owner}" = {
      after = [ "doma-folders-boot.service" ];
      wants = [ "doma-folders-boot.service" ];
    };
  };
}
