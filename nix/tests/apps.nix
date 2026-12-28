# Apps when the power fails, without a network, and while Nix clears away what nobody needs
# (`crates/machines/src/tests/apps.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-apps";
  test = "apps";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        apps = [
          "foot"
          "tailscale"
        ];
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes, and Tailscale waits for the network.
    virtualisation.vlans = [ ];
  };
  facts = { nodes }: { first = nodes.machine.system.build.installed; };
}
