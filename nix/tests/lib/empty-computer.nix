# Only the hardware: a computer with one disk of 40 GB, no network and nothing of this computer's Nix store. The systems that
# run on it are those on a drive and on the disk. The disk is a file, and every computer of a test has the same one.
{ config, lib, ... }:
let
  inherit (config.virtualisation.host) pkgs;
in
{
  virtualisation = {
    directBoot.enable = false;
    useEFIBoot = true;
    mountHostNixStore = false;
    useDefaultFilesystems = false;
    # NixOS insists on one.
    fileSystems = lib.mkForce {
      "/" = {
        device = "none";
        fsType = "tmpfs";
      };
    };
    diskImage = null;
    # The live system has everything it writes in memory.
    memorySize = 4096;
    cores = 2;
    vlans = [ ];
    qemu = {
      networkingOptions = lib.mkForce [ "-nic none" ];
      options = [
        "-vga none"
        "-device virtio-vga"
      ];
      drives = [ (import ./internal-disk.nix pkgs) ];
    };
  };
}
