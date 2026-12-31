# Apps when the power fails (`crates/machines/src/tests/apps.rs`).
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
        builds = false;
        apps = [ "foot" ];
        installedApps = [ "hello" ];
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes.
    virtualisation.vlans = [ ];
  };
}
