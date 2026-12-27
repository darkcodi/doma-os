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
  inherit (updates) nodes;
  facts = { nodes }: updates.facts nodes;
}
