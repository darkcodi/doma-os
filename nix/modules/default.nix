# Everything that makes a NixOS system a Doma system. `inputs` are those of this Doma build, `own` are the sources of what
# its programs are made with (`../own.nix`), `builds` has the programs for each platform (`../package.nix`), and `listed` the
# hashes of those that can be downloaded (`../programs.json`).
{
  inputs,
  own,
  builds,
  listed,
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
  doma.finished =
    let
      programs = listed.${pkgs.stdenv.hostPlatform.system} or null;
      # Tests put another Doma in its place.
      needs = map (
        program: if program == config.doma.build.doma then config.doma.package else program
      ) config.doma.build.finished;
      name = builtins.unsafeDiscardStringContext;
    in
    if programs == null then
      null
    else
      {
        inherit programs;
        needs = map (program: {
          plan = name program.drvPath;
          path = name program.outPath;
        }) needs;
      };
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
