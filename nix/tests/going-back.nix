# Three versions of a computer, a visit to the first one, and the way back (`crates/machines/src/tests/going_back.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-going-back";
  test = "going-back";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [
      "foot"
      "tailscale"
    ];
  };
}
