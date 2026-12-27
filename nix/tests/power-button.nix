# What a press of the real power button does at the sign-in, in a session, behind the lock screen and on a text console
# (`crates/machines/src/tests/power_button.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-power-button";
  test = "power-button";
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
    };
}
