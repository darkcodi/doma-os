# disko for the drive: the program that partitions a disk, with as little beside it as possible.
#
# It writes its script on the other computer, with nixpkgs. The packaged program would bring a second copy of nixpkgs
# along, and nixpkgs a compiler for its script, although nothing in there gets compiled.
{
  source,
  # The package, and where nixpkgs is in the store.
  program,
  nixpkgs,
}:
let
  # What disko calls `<nixpkgs>`.
  packages = builtins.toFile "nixpkgs-for-disko.nix" ''
    arguments:
    let
      pkgs = import ${nixpkgs} arguments;
    in
    pkgs
    // {
      writers = pkgs.writers.override {
        callPackages = pkgs.lib.callPackagesWith (pkgs // { makeBinaryWrapper = pkgs.makeWrapper; });
      };
    }
  '';
in
{
  inherit source packages;
  program = program.override (previous: {
    path = packages;
    # Only `disko-install` starts them. Doma's installer takes those of the live system.
    nixos-install-tools = previous.coreutils;
  });
}
