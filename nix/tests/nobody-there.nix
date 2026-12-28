# What happens on a whole computer when nobody is there: the picture, the password, displays that go off, and sleep
# (`crates/machines/src/tests/nobody_there.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-nobody-there";
  test = "nobody-there";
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
      # In all other tests, nothing happens by itself.
      environment.sessionVariables.DOMA_AWAY = lib.mkForce "";
    };
}
