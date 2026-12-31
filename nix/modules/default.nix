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
    (import ./apps.nix { nixpkgs = inputs.nixpkgs.outPath; })
    ./arrival.nix
    ./boot.nix
    ./boot-menu.nix
    (import ./build-server.nix {
      inherit own;
      source = inputs.self.outPath;
    })
    ./clipboard.nix
    ./clock.nix
    ./dbus.nix
    ./doma-keys.nix
    ./doma-keys-apps.nix
    ./doma-keys-1password.nix
    ./doma-keys-commands.nix
    ./doma-keys-ssh.nix
    ./firefox.nix
    ./first.nix
    ./guard.nix
    ./git.nix
    ./hardware.nix
    ./helpers.nix
    ./home.nix
    ./journal.nix
    ./keys.nix
    ./lookout.nix
    ./nix.nix
    ./options.nix
    ./packages.nix
    ./power.nix
    ./printing.nix
    ./projects.nix
    ./radios.nix
    ./room-sound.nix
    ./rooms.nix
    ./secrets.nix
    ./services.nix
    ./session.nix
    ./setup.nix
    ./splash.nix
    ./starts.nix
    ./storage.nix
    ./store.nix
    ./vm.nix
  ];

  doma.build = builds.${pkgs.stdenv.hostPlatform.system};
  doma.artifacts = config.doma.build.artifacts.downloads or null;
  doma.package = lib.mkDefault (
    if config.doma.heic then config.doma.build.doma else config.doma.build.without-heic
  );
  doma.finished =
    let
      programs = listed.${pkgs.stdenv.hostPlatform.system} or null;
      inherit (config.doma) package;
      # Those of `finished` in `../package.nix` that are in this system. An image has no dialog for a passphrase, for example.
      needs = [
        # A patch is put together locally after the old helper has checked its complete base.
        package.archiveBase or package
      ]
      # The program draws the name of the computer when the system is built.
      ++ lib.optionals config.boot.plymouth.enable (
        config.boot.plymouth.themePackages ++ [ config.doma.build.splash.draw ]
      )
      ++ [ config.doma.build.dress ]
      ++ lib.optional config.doma.bootMenu.enable config.doma.build.bootMenu.program
      ++ lib.optional config.doma.guard.asksForRoot config.doma.build.sudoGate;
      name = builtins.unsafeDiscardStringContext;
    in
    # A 0.2.6 helper must not preflight these local assembly plans as downloads
    # from its NAR cache. Their inputs are pinned and checked by the chosen source.
    if config.doma.build.artifacts or null != null then
      null
    else if package ? archiveBase && programs == null then
      throw "An archive update needs the checked base in nix/programs.json."
    else if programs == null then
      null
    else
      {
        inherit programs;
        needs = map (program: {
          plan = name program.drvPath;
          path = name program.outPath;
        }) needs;
      }
      // lib.optionalAttrs (package ? archiveBase) { inherit (package) archives; };
  # What a first profile pins its versions with. A system that was made from a folder has the lock file of that one.
  doma.recorded = (config.doma.build.artifacts.recorded or { }) // {
    # What the programs of this Doma were built with, for `doma hit`. Each version of the system on the disk keeps its own.
    "Cargo.lock" = ../../Cargo.lock;
    "flake.lock" = lib.mkDefault (
      builtins.toFile "flake.lock" (
        import ../lock.nix {
          inherit lib;
          inherit (inputs) self;
        }
      )
    );
  };

  # An installed computer has to be able to work out its next version without a network.
  doma.sources = lib.unique (
    lib.mapAttrsToList (_: input: input.outPath) (removeAttrs inputs [ "self" ])
    ++ [ inputs.self.outPath ]
    # These are others as soon as the owner has updated the packages.
    ++ lib.attrValues own
    ++ lib.optional (config.doma.package ? archiveBase) config.doma.build.archiveSource
  );
}
