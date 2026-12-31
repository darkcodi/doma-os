# An image as small as one can be that Try Doma starts from another Linux: a system without a desktop, and the part of Doma's own
# image that finds itself in memory (`nix/iso/memory.nix`). The real one has 2 GB, which takes minutes to load. `install.nix`
# starts one with a desktop, from a drive.
#
# Returns the file.
{ pkgs }:
let
  inherit (pkgs) lib;
  modules = pkgs.path + "/nixos/modules";
  system = pkgs.nixos {
    imports = [
      (modules + "/installer/cd-dvd/iso-image.nix")
      (modules + "/profiles/minimal.nix")
      (modules + "/testing/test-instrumentation.nix")
      ../../iso/memory.nix
    ];
    # The option of `nix/iso/default.nix`, which brings Doma along.
    options.doma.image.lightweight = lib.mkOption {
      type = lib.types.bool;
      default = false;
    };
    config = {
      # Try Doma only starts the other one, but the image has a line for both.
      specialisation.install.configuration = { };
      isoImage = {
        volumeID = "DOMA";
        makeEfiBootable = true;
        makeUsbBootable = true;
        makeBiosBootable = false;
        squashfsCompression = "zstd -Xcompression-level 3";
      };
      image.baseName = lib.mkForce "doma";
    };
  };
in
"${system.config.system.build.isoImage}/iso/doma.iso"
