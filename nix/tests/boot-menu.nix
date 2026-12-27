# The menu with the versions before the start, on a computer with several of them, one of which is broken
# (`crates/machines/src/tests/boot_menu.rs`).
{
  inputs,
  pkgs,
  doma,
  ...
}:
let
  updates = import ./lib/updates.nix { inherit inputs pkgs doma; };
  menu = {
    environment.systemPackages = [ pkgs.efibootmgr ];
    # The driver of the test wants to see every message of the kernel. Whoever sits here doesn't.
    boot.consoleLogLevel = pkgs.lib.mkForce 3;
    doma.bootMenu = {
      enable = true;
      # As on a laptop with 1920 x 1080. The display of a virtual machine says that it is a large one.
      scale = 150;
    };
  };
in
{
  name = "doma-boot-menu";
  test = "boot-menu";
  nodes = pkgs.lib.mapAttrs (_: node: {
    imports = [
      node
      menu
    ];
  }) updates.nodes;
  facts =
    { nodes }:
    updates.facts nodes
    // {
      inherit (nodes.machine.doma.bootMenu) install;
      breakable = "${nodes.machine.doma.build.bootMenu.breakable}/doma-boot-menu.efi";
    };
  # Every start takes its time, and there are many.
  seconds = 5400;
}
