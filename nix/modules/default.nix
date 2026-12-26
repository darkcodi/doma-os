# Everything that makes a NixOS system a Doma system. `inputs` are those of this Doma build, and `doma` finds its programs
# for a platform.
{ inputs, doma }:
{ lib, pkgs, ... }:
{
  imports = [
    inputs.agenix.nixosModules.default
    inputs.disko.nixosModules.disko
    inputs.home-manager.nixosModules.home-manager
    inputs.impermanence.nixosModules.impermanence
    ./boot.nix
    ./clipboard.nix
    ./hardware.nix
    ./helpers.nix
    ./home.nix
    ./nix.nix
    ./options.nix
    ./secrets.nix
    ./session.nix
    ./setup.nix
    ./splash.nix
    ./storage.nix
  ];

  doma.package = lib.mkDefault doma.${pkgs.stdenv.hostPlatform.system};
  # What a first profile pins its versions with. A system that was made from a folder has the lock file of that one.
  doma.recorded."flake.lock" = lib.mkDefault (
    builtins.toFile "flake.lock" (
      import ../lock.nix {
        inherit lib;
        inherit (inputs) self;
      }
    )
  );

  # An installed computer has to be able to work out its next version without a network.
  doma.sources = lib.mapAttrsToList (_: input: input.outPath) (removeAttrs inputs [ "self" ]) ++ [
    inputs.self.outPath
  ];
}
