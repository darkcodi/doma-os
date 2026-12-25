# The dangerous calls of the installer (src/danger.rs) with the real programs: disko, LUKS, Btrfs, loop devices and a USB
# drive, on disks that exist only in this virtual machine.
#
# `program` is `examples/virtual_disks.rs`, built. `disko` is the disko of Doma's flake, with its package.
#
# It also shows which tools an image needs so that disko can write its script without a network. They are in
# `system.extraDependencies` below, and an image for real computers needs the same ones.
{
  pkgs,
  disko,
  diskoPackage,
  program,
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
pkgs.testers.runNixOSTest {
  name = "doma-installer-disks";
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

  testScript = ''
    def run(*words: str) -> str:
        return machine.succeed("${program} " + " ".join(words)).strip()

    def disk(serial: str) -> str:
        return machine.succeed(f"readlink -f /dev/disk/by-id/virtio-{serial}").strip()

    machine.wait_for_unit("multi-user.target")
    target, usb = disk("doma-test-target"), disk("doma-test-usb")

    with subtest("An image goes to the drive byte for byte"):
        machine.succeed("mkdir /tmp/image /iso; head -c 20M /dev/urandom > /tmp/image/system")
        machine.succeed("xorriso -as mkisofs -quiet -V DOMA -o /tmp/doma.iso /tmp/image")
        run("write-image", "/tmp/doma.iso")
        machine.succeed(f"cmp -n $(stat -c %s /tmp/doma.iso) /tmp/doma.iso {usb}")
        # A drive that somebody uses is left alone.
        machine.succeed(f"mount -o ro {usb} /iso")
        machine.fail("${program} write-image /tmp/doma.iso")

    with subtest("Downloads go behind the image, and are still there later"):
        room = run("make-room", "500000000")
        machine.succeed(f"echo part > {room}/part", f"umount {room}")
        # The loop device went away together with the mount.
        machine.succeed("test -z \"$(losetup --list --noheadings)\"")
        run("make-room", "500000000")
        machine.succeed(f"grep part {room}/part")
        machine.succeed(f"umount {room}", f"cmp -n $(stat -c %s /tmp/doma.iso) /tmp/doma.iso {usb}")
        machine.fail("${program} make-room 5000000000")

    def check(devices: str, encrypted: bool) -> None:
        main, boot = devices.split(" ")
        machine.succeed("udevadm settle")
        for device in (main, boot):
            assert machine.succeed(f"readlink -f {device}").startswith(target), device
        # Closed, and nothing is mounted any more.
        machine.fail("test -e /dev/mapper/doma")
        machine.fail(f"findmnt --noheadings --list --output SOURCE | grep {target}")
        if encrypted:
            assert machine.succeed(f"cryptsetup luksDump {main} | grep Version:").split()[1] == "2"
            # As somebody types it when the computer starts.
            passphrase = r"""-n correct horse $(id) "battery" \n"""
            machine.succeed(f"printf %s '{passphrase}' | cryptsetup open --key-file - {main} doma")
            main = "/dev/mapper/doma"
        for name, file in (("root", "cleared"), ("nix", "system"), ("persistent", "kept"), ("old-roots", ".")):
            machine.succeed(f"mkdir -p /check && mount -o subvol={name} {main} /check && test -e /check/{file}")
            machine.fail("test -e /check/leftover")
            machine.succeed("umount /check")
        machine.succeed(f"mount {boot} /check && test -e /check/kernel && umount /check")
        if encrypted:
            machine.succeed("cryptsetup close doma")

    with subtest("Encrypted, on a disk with somebody's files"):
        machine.succeed(f"parted -s {target} mklabel gpt mkpart old 1MiB 9GiB && udevadm settle")
        machine.succeed(f"mkfs.ext4 -q {target}1")
        machine.succeed(f"mkdir -p /check && mount {target}1 /check")
        # Not while it is in use.
        machine.fail("${program} install encrypted")
        machine.succeed("umount /check")
        check(run("install encrypted").splitlines()[-1], True)

    with subtest("Again after an attempt that broke off in the middle"):
        run("break-off")
        machine.succeed("findmnt /run/doma-target/persistent", "test -e /dev/mapper/doma")
        check(run("install encrypted").splitlines()[-1], True)

    with subtest("Without encryption"):
        check(run("install open").splitlines()[-1], False)
        machine.succeed("test ! -e /run/doma-installer/passphrase")

    with subtest("Over an old Linux whose storage pool this system has opened by itself"):
        machine.succeed(f"wipefs -a {target}* && parted -s {target} mklabel gpt mkpart old 1MiB 9GiB && udevadm settle")
        machine.succeed(f"pvcreate -ff -y {target}1 && vgcreate fedora {target}1 && lvcreate -y -L 2G -n root fedora")
        machine.succeed("mkfs.ext4 -q /dev/fedora/root && sync")
        machine.shutdown()
        machine.start()
        machine.wait_for_unit("multi-user.target")
        target = disk("doma-test-target")
        machine.wait_until_succeeds("test -e /dev/mapper/fedora-root")
        # Not while somebody looks at their old files.
        machine.succeed("mkdir -p /check && mount /dev/mapper/fedora-root /check")
        machine.fail("${program} install encrypted")
        machine.succeed("umount /check && test -e /dev/mapper/fedora-root")
        check(run("install encrypted").splitlines()[-1], True)
  '';
}
