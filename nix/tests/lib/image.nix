# The offline image of the desktop in `drive`, with one file for the home folder in the profile.
{
  inputs,
  pkgs,
  desktop,
}:
import ../../iso/from-source.nix {
  inherit inputs pkgs desktop;
  folder = ./drive;
  through = "nix/tests/lib/build-for-a-drive";
  modules = [
    (import ./watched.nix { inherit desktop; })
    (
      { lib, options, ... }:
      {
        # Three times the speed for a little more space.
        config = lib.optionalAttrs (options ? isoImage) {
          isoImage.squashfsCompression = "zstd -Xcompression-level 3";
        };
      }
    )
  ];
}
