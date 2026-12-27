# What the activation helper does with versions that the boot menu knows (`crates/machines/src/tests/retry.rs`).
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
  name = "doma-retry";
  test = "retry";
  inherit (updates) nodes;
  facts = { nodes }: updates.facts nodes;
}
