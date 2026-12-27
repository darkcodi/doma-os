# Each commit is a line of the menu before the start (`crates/machines/src/tests/commits.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-commits";
  test = "commits";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ];
    build = "nix/tests/lib/build-with-a-menu";
    modules = [ ./lib/with-a-menu.nix ];
  };
}
