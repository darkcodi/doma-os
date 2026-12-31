# Reads the folder that Doma writes for a version (services/activation-helper/src/flake.rs).
#
#   setup.json      the checked profile for one computer
#   snapshot.json   what the version consists of
#   hardware.json   the computer's name and hardware settings. Missing for images
#   flake.lock      every version it uses. The system only passes it on, for the next one
#   apps-apart      empty. Whoever builds the system makes the set of apps beside it (modules/apps.nix)
#   folder-programs/…  Cargo binaries and the installed boot menu, only for a Folder snapshot
#   boot-inputs     fingerprint of the installed boot menu's sources
#   assets/…        files that the setup names, and secrets/ with encrypted passwords
#
# The folder is data. Nothing in it is ever run, and its own path never gets into a system: every new wallpaper would
# lead to another one.
{ lib }:
folder:
let
  exists = name: builtins.pathExists (folder + "/${name}");
  json = name: builtins.fromJSON (builtins.readFile (folder + "/${name}"));

  schema = 1;
  setup =
    let
      read = json "setup.json";
      found = read.schema or null;
    in
    if found == schema then
      read
    else if builtins.isInt found && found > schema then
      throw "schema: this profile is for a newer Doma. It has format ${toString found}, and this build knows up to ${toString schema}."
    else
      throw "schema: this build of Doma reads format ${toString schema} of a profile, and this one has ${builtins.toJSON found}.";

  machine =
    if exists "hardware.json" then
      json "hardware.json"
    else
      throw "hardware.json is missing, so nothing says which computer this system is for.";

  # One file of the folder, by the name it has in the setup. Doma has checked these names already. Nix checks them again,
  # because a file from elsewhere would end up where every program can read it.
  file =
    name:
    if lib.any (part: part == "" || part == "." || part == "..") (lib.splitString "/" name) then
      throw "${builtins.toJSON name} isn't a file of this profile."
    else if !exists name then
      throw "${builtins.toJSON name} is missing from this version."
    else
      builtins.path {
        path = folder + "/${name}";
        # Only some characters are fine in the name of a store path.
        name = "doma-${builtins.substring 0 16 (builtins.hashString "sha256" name)}";
      };

  # The same bytes as in the folder, without a tie to it.
  copy = name: builtins.toFile (baseNameOf name) (builtins.readFile (folder + "/${name}"));

in
{
  # What the folder says about any system made from it.
  settings = {
    doma = {
      inherit setup;
      files = file;
      recorded =
        lib.genAttrs (lib.filter exists [
          "setup.json"
          "snapshot.json"
          "hardware.json"
          "flake.lock"
        ]) copy
        # For a session that starts with the recorded setup.
        // lib.optionalAttrs (setup.appearance ? wallpaper && exists setup.appearance.wallpaper.file) {
          ${setup.appearance.wallpaper.file} = file setup.appearance.wallpaper.file;
        }
        # Which passwords the system has, each by the hash of its encrypted file. The snapshot doesn't have them, because every
        # version works with those of today, and Doma has to know whether a system still does.
        // {
          "passwords.json" = builtins.toFile "passwords.json" (
            builtins.toJSON (
              lib.mapAttrs (_: name: builtins.hashFile "sha256" (file "secrets/${name}")) (
                if exists "secrets/secrets.json" then (json "secrets/secrets.json").secrets else { }
              )
            )
          );
        };
      passwords =
        if exists "secrets/secrets.json" then
          {
            list = json "secrets/secrets.json";
            file = name: file "secrets/${name}";
          }
        else
          null;
    };
    system.stateVersion = "26.11";
  };

  # And what it says about the one computer it is for. An image always brings its apps along.
  computer = {
    doma.computer = machine.computer;
    doma.hardware = machine.hardware;
    doma.apps.inside = !exists "apps-apart";
  };

  localBuild = exists "snapshot.json" && (json "snapshot.json").build.from or null == "folder";

  platform = if exists "hardware.json" then machine.hardware.platform else "x86_64-linux";
}
