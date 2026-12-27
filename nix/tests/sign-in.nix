# From switching the computer on to a folder that is still there tomorrow, as its owner does it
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
