# What the installer found out about a computer. A system for a preview or an image has no such settings.
{ config, lib, ... }:
let
  inherit (config.doma) hardware;
in
{
  config = lib.mkIf (hardware != null) {
    nixpkgs.hostPlatform = hardware.platform;

    hardware.enableRedistributableFirmware = hardware.firmware;
    hardware.cpu.amd.updateMicrocode = (hardware.microcode or null) == "amd";
    hardware.cpu.intel.updateMicrocode = (hardware.microcode or null) == "intel";

    boot.kernelModules = hardware.kernel-modules;
    boot.initrd.availableKernelModules = hardware.initrd-modules;
    # Loaded early, so that the passphrase is asked for in the right resolution.
    boot.initrd.kernelModules = hardware.graphics;

    doma.disk =
      let
        disk =
          if hardware.disk == [ ] then
            throw "disk: the hardware settings of ${config.doma.computer} name no disk, so nothing says where the system is."
          else
            lib.head hardware.disk;
      in
      {
        device = disk.device;
        encrypted = disk.encrypted;
        # Without a name of its own, it is the partition that the layout in `disk.nix` makes. Kernels must never land on
        # the root, which is empty at the next start.
        boot = disk.boot or "/dev/disk/by-partlabel/disk-doma-boot";
      };
  };
}
