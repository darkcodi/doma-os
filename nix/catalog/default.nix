# The catalog of all apps, for Software, Search and every sentence with the name of an app in it.
#
# The result is one file, `share/doma/catalog.bin` of a Doma build. Its `pictures` are a folder with pictures of apps,
# `share/doma/app-pictures` beside it.
#
# Everything comes from the package list that nixpkgs publishes for exactly the locked version, so nixpkgs isn't evaluated
# here. That would take minutes and several gigabytes. After an update, a computer makes the catalog for the newer versions
# by itself (`crates/updates`). When `flake.lock` moves in this repository, `nix/catalog/update.sh` follows it.
{
  pkgs,
  runCommand ? pkgs.runCommand,
  # The program `doma-catalog`. It is in the workspace, so whoever has built that can pass it on.
  program ? pkgs.callPackage ./program.nix { },
}:
let
  inherit (pkgs) lib;
  sources = lib.importJSON ./sources.json;
  # What apps with a window say about themselves, by their names in nixpkgs.
  appstream = pkgs.fetchFromGitHub {
    inherit (sources.appstream)
      owner
      repo
      rev
      hash
      ;
  };
  sections = [
    "nixos-unstable"
    "nixos-unstable-unfree"
  ];

  pictures = runCommand "doma-app-pictures" { } (
    ''
      mkdir $out
    ''
    + lib.concatMapStrings (section: ''
      tar --extract --gzip --no-same-owner --directory=$out \
        --file=${appstream}/appstream/${section}/icons-64x64.tar.gz
    '') sections
  );
in
runCommand "doma-catalog.bin"
  {
    packages = pkgs.fetchurl { inherit (sources.nixpkgs.packages) url hash; };
    nativeBuildInputs = [ program ];
    passthru = { inherit pictures program; };
  }
  ''
    # The name says that the list is packed.
    ln -s $packages packages.json.br
    doma-catalog make \
      --packages packages.json.br \
      ${
        lib.concatMapStringsSep " " (
          section: "--appstream ${appstream}/appstream/${section}/Components-x86_64-linux.xml.gz"
        ) sections
      } \
      --revision ${sources.nixpkgs.revision} \
      --time ${toString sources.nixpkgs.time} \
      --out $out
  ''
