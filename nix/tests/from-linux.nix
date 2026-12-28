# From another Linux to Doma without a USB drive (`crates/machines/src/tests/from_linux.rs`), on a laptop with 8 GB of memory.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  passphrase = "my passphrase";
  image = import ./lib/image.nix {
    inherit
      inputs
      pkgs
      desktop
      passphrase
      ;
  };
  # Try Doma, as its packages have it (nix/try), for this image. No window: this Linux has no desktop.
  app = pkgs.runCommand "try-doma-for-the-test" { } ''
    mkdir $out
    cat > $out/image.toml <<END
    version = "0.0.0"
    address = ""
    size = $(stat --dereference --format %s ${image}/doma.iso)
    sha256 = "$(sha256sum < ${image}/doma.iso | cut -c 1-64)"
    END
    ln -s ${image}/doma.iso $out/doma-0.0.0.iso
    printf '#!/bin/sh\nDOMA_TRY=%s exec %s "$@"\n' $out ${desktop.try}/bin/doma-try > $out/doma-try
    chmod +x $out/doma-try
  '';
in
{
  name = "doma-from-linux";
  test = "from-linux";

  nodes = {
    # After the installation: the same disk, and nothing else.
    machine = import ./lib/empty-computer.nix;

    linux =
      { config, lib, ... }:
      {
        environment.systemPackages = [
          pkgs.e2fsprogs
          pkgs.kexec-tools
        ];
        # Somebody at this Linux types a password for the app. Here, the app only looks whether that is possible.
        security.polkit.enable = true;
        virtualisation = {
          useEFIBoot = true;
          diskImage = null;
          # Of 8 GB, a laptop gives a part to its graphics.
          memorySize = 7600;
          cores = 2;
          vlans = [ ];
          qemu = {
            networkingOptions = lib.mkForce [ "-nic none" ];
            options = [
              "-vga none"
              "-device virtio-vga"
            ];
            drives = [ (import ./lib/internal-disk.nix config.virtualisation.host.pkgs) ];
          };
        };
      };
  };

  facts = { inherit app image passphrase; };
}
