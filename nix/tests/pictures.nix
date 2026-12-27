# Whether the process without rights that reads pictures works on a real system: started through the links of the store, for
# the viewer and for Explorer (`crates/machines/src/tests/pictures.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-pictures";
  test = "pictures";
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
