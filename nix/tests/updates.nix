# An update from start to end, with a made-up internet (`crates/machines/src/tests/updates.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  internet = import ./lib/internet.nix { inherit inputs pkgs; };
in
{
  name = "doma-updates";
  test = "updates";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [
      "foot"
      "tailscale"
    ];
    installedApps = [ "foot" ];
    inherit (internet.old) revision;
    more = internet.module;
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      old-version = internet.old.version;
      old-revision = internet.old.revision;
      new-version = internet.new.version;
      new-revision = internet.new.revision;
    };
}
