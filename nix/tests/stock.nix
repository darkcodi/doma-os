# What a stock Doma writes into the home folder, and that a restart takes nothing of it that somebody would miss
# (`crates/machines/src/tests/stock.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-stock";
  test = "stock";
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
      # The apps of nix/starter, as its owner gets them: without settings of a test.
      environment.systemPackages = [
        pkgs.firefox
        pkgs.foot
      ];
    };
}
