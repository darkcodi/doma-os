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

  facts = { inherit image passphrase; };
}
