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
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        builds = false;
        installedApps = [ "hello" ];
        # Its set of apps comes along with it.
        versions.second = {
          software.apps = [
            "foot"
            "hello"
          ];
          services.tailscale = true;
        };
        # The firmware begins with Doma's menu, as after an installation.
        modules = [
          (
            { lib, ... }:
            {
              boot.loader.efi.canTouchEfiVariables = lib.mkOverride 40 true;
              doma.bootMenu = {
                # What the test looks for on the display.
                scale = 100;
                # A busy computer may take its time until the key is there. The watchdog wouldn't wait longer.
                wait = 10000;
              };
            }
          )
        ];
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
