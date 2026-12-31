# A bad update, and going back past a kept folder (`crates/machines/src/tests/bad_update.rs`).
{
  inputs,
  pkgs,
  doma,
  ...
}:
let
  updates = import ./lib/updates.nix { inherit inputs pkgs doma; };
in
{
  name = "doma-bad-update";
  test = "bad-update";
  nodes = {
    machine = updates.with-versions [
      "bad"
      "newer"
    ];
    inherit (updates) bad newer;
  };
  facts =
    { nodes }:
    {
      good = nodes.machine.system.build.toplevel;
      bad = nodes.bad.system.build.toplevel;
      newer = nodes.newer.system.build.toplevel;
    };
}
