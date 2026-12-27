# Installing an app on a computer that builds and switches by itself (`crates/machines/src/tests/switch.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-switch";
  test = "switch";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ];
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      # Doma itself, for somebody else's profile that comes with another one.
      source = inputs.self;
    };
}
