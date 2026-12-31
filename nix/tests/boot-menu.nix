# The menu with the versions before the start (`crates/machines/src/tests/boot_menu.rs`), on a computer that begins without it,
# as one that was installed before there was any. Its update brings the menu.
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
  name = "doma-boot-menu";
  test = "boot-menu";
  nodes = {
    machine.imports = [
      (updates.with-versions [ "newer" ])
      ./lib/quiet-start.nix
    ];
    newer = {
      imports = [
        updates.newer
        ./lib/quiet-start.nix
      ];
      # What the installer leaves on a real computer. The disk of a test was made without a firmware.
      boot.loader.efi.canTouchEfiVariables = pkgs.lib.mkForce true;
      doma.bootMenu = {
        # As on a laptop with 1920 x 1080. The splash has the same dialog, and the test knows the menu by its size.
        scale = 150;
        # Longer than for a person, so that the key also comes in time on a busy computer.
        wait = 3000;
      };
    };
  };
  facts =
    { nodes }:
    {
      good = nodes.machine.system.build.toplevel;
      newer = nodes.newer.system.build.toplevel;
    };
}
