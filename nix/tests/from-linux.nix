# From another Linux to Doma without a USB drive (`crates/machines/src/tests/from_linux.rs`).
{ pkgs, desktop, ... }:
let
  image = import ./lib/small-image.nix { inherit pkgs; };
  # Try Doma, as its packages have it (nix/try), for this image. No window: this Linux has no desktop.
  app = pkgs.runCommand "try-doma-for-the-test" { } ''
    mkdir $out
    cat > $out/image.toml <<END
    version = "0.0.0"
    address = ""
    size = $(stat --dereference --format %s ${image})
    sha256 = "$(sha256sum < ${image} | cut -c 1-64)"
    END
    ln -s ${image} $out/doma-0.0.0.iso
    printf '#!/bin/sh\nDOMA_TRY=%s exec %s "$@"\n' $out ${desktop.try}/bin/doma-try > $out/doma-try
    chmod +x $out/doma-try
  '';
in
{
  name = "doma-from-linux";
  test = "from-linux";
  nodes.machine =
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
        memorySize = 4096;
        cores = 4;
        vlans = [ ];
        qemu = {
          networkingOptions = lib.mkForce [ "-nic none" ];
          drives = [ (import ./lib/internal-disk.nix config.virtualisation.host.pkgs) ];
        };
      };
    };
  facts = { inherit app; };
}
