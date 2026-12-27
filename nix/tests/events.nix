# Who may read the journal, how much of it is kept, and what Event Viewer shows of it (`crates/machines/src/tests/events.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-events";
  test = "events";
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
