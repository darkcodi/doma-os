# From another Linux to Doma without a USB drive (docs/INSTALLER.md, "Without a USB drive"), on a laptop with 8 GB of memory.
# The other Linux keeps its files on the only disk. Trying Doma leaves them there, and installing replaces them.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  ofTheFiles = "my passphrase";
  ofTheDisk = "open sesame";
  image = import ./lib/image.nix {
    inherit inputs pkgs desktop;
    passphrase = ofTheFiles;
  };
in
{
  name = "doma-from-linux";
  enableOCR = true;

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

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/installer.py
    + ''


      def go_to_doma(choice: str) -> None:
          """What the owner types into the other Linux. Everything after that is Doma's live desktop."""
          machine.succeed("mkdir -p /drive && mount -o ro,loop ${image}/doma.iso /drive")
          machine.execute(f"echo | bash /drive/start-from-linux.sh {choice} >&2 &", check_output=False)
          machine.connected = False
          machine.connect()
          desktop_is_up(VISITOR)
          wait_for_window("deskbar", user=VISITOR)
          machine.succeed("test -e /iso/nix-store.squashfs")
          machine.log(machine.succeed("free --mega; losetup --list; df -h / /run /nix/.rw-store"))
          # The installer writes the boot entry there.
          machine.succeed("ls /sys/firmware/efi/efivars | grep -q BootOrder")


      installed, machine = machine, linux

      with subtest("Another Linux has its files on the disk"):
          machine.start()
          machine.wait_for_unit("multi-user.target")
          machine.succeed(
              "mkfs.ext4 -q /dev/vda && mount /dev/vda /var/tmp && echo mine > /var/tmp/letter.txt && sync"
          )

      with subtest("It says what is wrong, and changes nothing"):
          machine.succeed("mkdir -p /drive && mount -o ro,loop ${image}/doma.iso /drive")
          said = machine.fail("runuser -u nobody -- bash /drive/start-from-linux.sh 2>&1")
          assert "sudo" in said, said
          said = machine.fail("bash /drive/start-from-linux.sh everything 2>&1")
          assert "Usage" in said, said
          said = machine.fail("TMPDIR=/run bash /drive/start-from-linux.sh 2>&1 < /dev/null")
          assert "MB left" in said, said
          assert machine.succeed("ls /var/tmp").split() == ["letter.txt", "lost+found"]
          machine.succeed("umount /drive")

      with subtest("Try Doma from memory, and the disk keeps everything"):
          go_to_doma("try")
          photo("01-try")
          disk_is_untouched()
          machine.crash()
          machine.start()
          machine.wait_for_unit("multi-user.target")
          machine.succeed("mount /dev/vda /var/tmp")
          assert machine.succeed("ls /var/tmp").split() == ["letter.txt", "lost+found"]
          assert machine.succeed("cat /var/tmp/letter.txt") == "mine\n"

      go_to_doma("install")
      install_doma("${ofTheFiles}", "${ofTheDisk}")

      with subtest("The computer starts Doma from its disk"):
          machine = installed
          machine.start()
          # In the words of Doma's own screen. The console would ask for the passphrase, too.
          machine.wait_for_text("(?i)passphrase of the disk", timeout=PATIENCE)
          machine.send_chars("${ofTheDisk}\n")
          sign_in("amber")
          photo("08-signed-in")
          assert "crypto_LUKS" in machine.succeed("lsblk --noheadings --output FSTYPE /dev/vda")
          assert amber("cat Documents/tips.txt Documents/private.txt") == "save often\na letter only for me\n"
          failed = machine.succeed("systemctl list-units --failed --no-legend --plain")
          assert not failed.strip(), failed
    '';
}
