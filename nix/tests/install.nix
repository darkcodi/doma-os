# From an image on a USB drive to a computer with its own Doma (`crates/machines/src/tests/install.rs`).
#
# The drive and the disk are files. Nothing here ever opens a device of the computer that runs the test.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  image = import ./lib/image.nix { inherit inputs pkgs desktop; };
in
{
  name = "doma-install";
  test = "install";
  # The question for the passphrase comes before anything that could tell a test what is on the display.
  nodes.machine = import ./lib/empty-computer.nix;
  facts = {
    inherit image;
    inherit (pkgs) hello foot;
    colors = builtins.hashFile "sha256" ./lib/drive/assets/two-colors.png;
  };
}
