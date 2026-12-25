# Runs a system from its own disk (`nix/image.nix`), as a real computer does: UEFI starts systemd-boot, and that starts
# one of the versions in the boot menu. For tests of versions, which a kernel straight from the store can't show.
{
  config,
  lib,
  modulesPath,
  ...
}:
let
  inherit (config.virtualisation.host) pkgs;
  # The finished disk is never written to. What a test does goes into a file beside it, which every restart finds again.
  disk = pkgs.writeShellScript "doma-whole-disk" ''
    set -euo pipefail
    disk=$PWD/whole.qcow2
    if [ ! -e "$disk" ]; then
      ${pkgs.qemu-utils}/bin/qemu-img create -q -f qcow2 -b ${config.system.build.diskoImages}/doma.qcow2 -F qcow2 "$disk"
    fi
    echo "$disk"
  '';
in
{
  imports = [ (modulesPath + "/virtualisation/qemu-vm.nix") ];

  boot.loader.timeout = 1;
  # Test machines leave both out, because most of them never change.
  system.switch.enable = true;
  nix.enable = true;

  virtualisation = {
    directBoot.enable = false;
    useEFIBoot = true;
    # Everything the system needs has to be on its disk.
    mountHostNixStore = false;
    # What is mounted where says the system itself, and nobody else.
    useDefaultFilesystems = false;
    fileSystems = lib.mkForce { };
    diskImage = null;
    memorySize = 2048;
    qemu.drives = [
      {
        name = "whole";
        file = ''"$(${disk})"'';
        driveExtraOpts.cache = "writeback";
      }
    ];
  };
}
