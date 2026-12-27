# The menu with the versions before the start (`crates/machines/src/tests/boot_menu.rs`), on a computer that begins without it,
# as one that was installed before there was any. Its updates bring the menu, one of them has no greeter, and the last one has
# the menu turned off.
{
  inputs,
  pkgs,
  doma,
  ...
}:
let
  updates = import ./lib/updates.nix { inherit inputs pkgs doma; };
  known = {
    environment.systemPackages = [ pkgs.efibootmgr ];
    # The driver of the test wants to see every message of the kernel. Whoever sits here doesn't.
    boot.consoleLogLevel = pkgs.lib.mkForce 3;
    # As the installer does it for a real display. Otherwise Plymouth waits eight seconds for one, and a virtual machine on a
    # busy computer needs longer.
    boot.initrd.kernelModules = [ "bochs" ];
  };
  # What the installer leaves on a real computer. The disk of a test was made without a firmware.
  installed = {
    boot.loader.efi.canTouchEfiVariables = pkgs.lib.mkForce true;
    # As on a laptop with 1920 x 1080. The display of a virtual machine says that it is a large one.
    doma.bootMenu.scale = 150;
  };
  with-more = modules: node: { imports = [ node ] ++ modules; };
in
{
  name = "doma-boot-menu";
  test = "boot-menu";
  nodes = {
    machine = with-more [
      known
      (
        { nodes, ... }:
        {
          system.extraDependencies = [
            nodes.off.system.build.toplevel
            nodes.newer.doma.build.bootMenu.breakable
          ];
        }
      )
    ] updates.nodes.machine;
    bad = with-more [
      known
      installed
    ] updates.nodes.bad;
    newer = with-more [
      known
      installed
    ] updates.nodes.newer;
    off = with-more [
      known
      installed
      { doma.bootMenu.enable = false; }
    ] updates.nodes.newer;
  };
  facts =
    { nodes }:
    updates.facts nodes
    // {
      off = nodes.off.system.build.toplevel;
      inherit (nodes.newer.doma.bootMenu) install;
      breakable = "${nodes.newer.doma.build.bootMenu.breakable}/doma-boot-menu.efi";
    };
  # Every start takes its time, and there are many.
  seconds = 5400;
}
