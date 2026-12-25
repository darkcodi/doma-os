# The offline image of the desktop in `drive`, with one file that is in the profile, and an encrypted one that is added.
{
  inputs,
  pkgs,
  desktop,
  # Opens the file that goes along.
  passphrase,
}:
import ../../iso/from-source.nix {
  inherit inputs pkgs desktop;
  folder = ./drive;
  place = "nix/tests/lib/drive";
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
  home = ''
    mkdir $HOME/Documents
    echo "save often" > $HOME/Documents/tips.txt
    echo "a letter only for me" > $HOME/Documents/private.txt
    echo ${pkgs.lib.escapeShellArg passphrase} > passphrase
  '';
  words = "--extra $HOME/Documents/private.txt --passphrase $PWD/passphrase";
}
