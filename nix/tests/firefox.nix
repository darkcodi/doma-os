# Firefox in Doma's colors and edges, without a word of its owner about that (`crates/machines/src/tests/firefox.rs`).
{
  pkgs,
  lib,
  desktop,
  vm,
  ...
}:
{
  name = "doma-firefox";
  test = "firefox";
  # Every color of Doma, and one that only its picture for Reload has.
  facts = (lib.importTOML ../../crates/look/assets/look.toml).color // {
    reload = lib.head (
      builtins.match ".*fill=\"(#[0-9A-F]{6})\".*" (
        lib.readFile ../../crates/look/assets/icons/16/refresh.svg
      )
    );
  };
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      # Firefox takes more than all of Doma.
      virtualisation.memorySize = lib.mkForce 3072;
      # As with `software.apps` in a profile.
      environment.systemPackages = [ pkgs.firefox ];
    };
}
