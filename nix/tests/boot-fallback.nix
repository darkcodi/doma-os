# A menu before the start that is broken (`crates/machines/src/tests/boot_fallback.rs`).
{
  inputs,
  pkgs,
  doma,
  ...
}:
let
  updates = import ./lib/updates.nix { inherit inputs pkgs doma; };
in
{
  name = "doma-boot-fallback";
  test = "boot-fallback";
  nodes.machine =
    { config, lib, ... }:
    {
      imports = [
        (updates.with-versions [ ])
        ./lib/quiet-start.nix
      ];
      # What the installer leaves on a real computer.
      boot.loader.efi.canTouchEfiVariables = lib.mkForce true;
      system.extraDependencies = [ config.doma.build.bootMenu.breakable ];
    };
  facts =
    { nodes }:
    let
      inherit (nodes.machine.doma) bootMenu build;
    in
    {
      good = nodes.machine.system.build.toplevel;
      # Puts the menu on the disk, but one that does what a file beside it says.
      install =
        builtins.replaceStrings [ "${build.bootMenu.program}/" ] [ "${build.bootMenu.breakable}/" ]
          bootMenu.install;
    };
}
