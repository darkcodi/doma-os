# A new app that has to ask (`crates/machines/src/tests/rooms.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-rooms";
  test = "rooms";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma = {
        package = lib.mkForce (
          import ./lib/seen.nix {
            inherit pkgs;
            doma = desktop;
          }
        );
        apps.overlays = [ ./lib/asking-app.nix ];
        setup = lib.mkForce (lib.importJSON ../checks/setup.json // { software.apps = [ "probe" ]; });
      };
    };
}
