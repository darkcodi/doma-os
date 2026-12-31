# Only the hardware: a computer with one disk of 40 GB, no network and nothing of this computer's Nix store. The systems that
# run on it are those on a drive and on the disk.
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
    # The live system has everything it writes in memory, and what it has read from the drive already.
    memorySize = 6144;
    cores = 4;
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
