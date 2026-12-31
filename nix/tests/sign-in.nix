# From the greeter to the desktop, behind the lock screen and out again
# (`crates/machines/src/tests/sign_in.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-sign-in";
  test = "sign-in";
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
