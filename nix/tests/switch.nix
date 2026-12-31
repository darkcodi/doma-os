# An app, and then a version with a service, on a computer that somebody uses (`crates/machines/src/tests/switch.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-switch";
  test = "switch";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        builds = false;
        apps = [ "foot" ];
        versions.second.services.tailscale = true;
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes, and Tailscale waits for the network.
    virtualisation.vlans = [ ];
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      inherit (nodes.machine.system.build.versions) second;
    };
}
