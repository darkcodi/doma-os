# Everything that makes a NixOS system a Doma system. `inputs` are those of this Doma build, `own` are the sources of what
# its programs are made with (`../own.nix`), and `builds` has the programs for each platform (`../package.nix`).
{
  inputs,
  own,
  builds,
}:
{
  config,
  lib,
  pkgs,
  ...
}:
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

  doma.build = builds.${pkgs.stdenv.hostPlatform.system};
  doma.package = lib.mkDefault config.doma.build.doma;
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
  doma.sources = lib.unique (
    lib.mapAttrsToList (_: input: input.outPath) (removeAttrs inputs [ "self" ])
    ++ [ inputs.self.outPath ]
    # These are others as soon as the owner has updated the packages.
    ++ lib.attrValues own
  );
}
