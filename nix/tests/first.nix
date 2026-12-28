# Who goes first when there isn't enough for all, on a whole system (`crates/machines/src/tests/first.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-first";
  test = "first";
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
      environment.systemPackages = [
        pkgs.foot
        pkgs.xterm
      ];
    };
}
