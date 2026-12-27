# The dangerous calls of the installer on disks that exist only in this virtual machine
# (`crates/machines/src/tests/installer_disks.rs`).
#
# `program` is `examples/virtual_disks.rs`, built. `disko` is the disko of Doma's flake, with its package. `tests` is the program
# with all tests in virtual machines.
#
# It also shows which tools an image needs so that disko can write its script without a network. They are in
# `system.extraDependencies` below, and an image for real computers needs the same ones.
{
  pkgs,
  disko,
  diskoPackage,
  program,
  tests,
}:
let
  inherit (pkgs) lib;
  # Any layout of the same shape. Only the tools for building it are used.
  sample =
    encrypted:
    let
      btrfs = {
        type = "btrfs";
        subvolumes.root.mountpoint = "/";
      };
    in
    (import disko { inherit lib; })._cliDestroyFormatMount {
      disko.devices.disk.doma = {
        type = "disk";
        device = "/dev/sample";
        content = {
          type = "gpt";
          partitions.boot = {
            size = "1G";
            type = "EF00";
            content = {
              type = "filesystem";
              format = "vfat";
              mountpoint = "/boot";
            };
          };
          partitions.main = {
            size = "100%";
            content =
              if encrypted then
                {
                  type = "luks";
                  name = "doma";
                  settings.keyFile = "/key";
                  content = btrfs;
                }
              else
                btrfs;
          };
        };
      };
    } pkgs;
in
import ../../../../nix/tests/lib/run.nix { inherit pkgs tests; } {
  name = "doma-installer-disks";
  test = "installer-disks";
  nodes.machine =
    { ... }:
    {
      virtualisation = {
        memorySize = 2048;
        cores = 2;
        writableStore = true;
        # It has to know after a restart what it built before.
        writableStoreUseTmpfs = false;
        emptyDiskImages = [
          {
            size = 45056;
            driveConfig.deviceExtraOpts.serial = "doma-test-target";
          }
          {
            size = 2048;
            driveConfig.deviceExtraOpts.serial = "doma-test-usb";
          }
        ];
      };
      boot.supportedFilesystems.btrfs = true;
      environment.systemPackages = [
        diskoPackage
        pkgs.btrfs-progs
        pkgs.cryptsetup
        pkgs.dosfstools
        pkgs.e2fsprogs
        pkgs.libisoburn
        pkgs.lvm2.bin
        pkgs.parted
      ];
      system.extraDependencies = [
        (sample true)
        (sample false)
        (sample true).inputDerivation
        pkgs.stdenv
        pkgs.stdenvNoCC
        pkgs.makeWrapper
        pkgs.makeBinaryWrapper
        pkgs.shellcheck-minimal
      ];
      nix.settings.substituters = lib.mkForce [ ];
    };

  facts = { inherit program; };
}
