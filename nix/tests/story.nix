# A computer that gets everything back from a commit (`crates/machines/src/tests/story.rs`).
#
# The app is a terminal, because Blender needs 4.8 GB. Its own files are on the disk already, in place of a package cache.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-story";
  test = "story";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    computer = "laptop";
    apps = [ "foot" ];
  };
}
