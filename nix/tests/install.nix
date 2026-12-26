# Acceptance test 8 in docs/TESTING.md, "Install offline": from an image on a USB drive to a computer with its own Doma. The
# computer has an empty disk, no network adapter and nothing of this computer's Nix store. Its owner tries Doma, clicks
# through the installer, restarts without the drive, and signs in.
#
# The drive and the disk are files. Nothing here ever opens a device of the computer that runs the test.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  # What opens the added file, and what opens the disk.
  ofTheFiles = "my passphrase";
  ofTheDisk = "open sesame";
  image = import ./lib/image.nix {
    inherit inputs pkgs desktop;
    passphrase = ofTheFiles;
  };
in
{
  name = "doma-install";
  # The question for the passphrase comes before anything that could tell a test what is on the display.
  enableOCR = true;

  nodes.machine = import ./lib/empty-computer.nix;

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/installer.py
    + ''


      # The wallpaper: its upper and its lower half.
      WALLPAPER = [(200, 80, 40), (30, 110, 90)]


      def plug_in() -> None:
          """The drive is in the computer from its next start on."""
          os.environ["QEMU_OPTS"] = (
              "-device qemu-xhci,id=ports -drive if=none,id=stick,format=raw,readonly=on,file=${image}/doma.iso "
              "-device usb-storage,bus=ports.0,drive=stick,removable=on,bootindex=1"
          )


      def pull_out() -> None:
          os.environ["QEMU_OPTS"] = ""


      def marked() -> int | None:
          """How far down the marked line of the boot menu is. It is the only thing there with this blue."""
          size, found = pixels()
          width = int(size.split()[0])
          middle = [found[at : at + 3] for at in range(width // 2 * 3, len(found), width * 3)]
          blue = [row for row, (r, g, b) in enumerate(middle) if r < 20 and g < 20 and b > 140]
          return blue[0] if blue else None


      def wait_for_mark(after: int = -1) -> int:
          """The menu goes on by itself after ten seconds, and reading text from a picture takes longer than that."""
          end = time.monotonic() + SOON
          while True:
              row = marked()
              if row is not None and row > after:
                  return row
              assert time.monotonic() < end, f"no boot menu, or its mark stays at {row}"
              time.sleep(0.2)


      def start_live(choice: str) -> None:
          machine.start()
          first = wait_for_mark()
          if choice == "Install Doma":
              machine.send_key("down")
              wait_for_mark(after=first)
          machine.screenshot("menu-" + choice.split()[0].lower())
          machine.send_key("ret")
          desktop_is_up(VISITOR)
          wait_for_window("taskbar", user=VISITOR)
          assert machine.succeed("ls /sys/class/net").split() == ["lo"]


      def wallpaper_is_there() -> None:
          screen_settles()
          _, found = pixels()
          some = [found[at : at + 3] for at in range(0, len(found) - 2, 3 * 97)]
          for color in WALLPAPER:
              alike = sum(all(abs(a - b) < 8 for a, b in zip(pixel, color)) for pixel in some)
              assert alike > len(some) / 5, f"{color}: {alike} of {len(some)} pixels"


      def programs_are_there() -> None:
          for program, path in {"hello": "${pkgs.hello}", "foot": "${pkgs.foot}"}.items():
              found = machine.succeed(f"readlink -f /run/current-system/sw/bin/{program}").strip()
              assert found == f"{path}/bin/{program}", found


      plug_in()

      with subtest("Try Doma shows the desktop, and leaves the disk alone"):
          start_live("Try Doma")
          wallpaper_is_there()
          photo("01-try")
          programs_are_there()
          disk_is_untouched()
          machine.crash()

      start_live("Install Doma")
      install_doma("${ofTheFiles}", "${ofTheDisk}")

      with subtest("Without the drive, the computer asks for the passphrase and starts from its disk"):
          pull_out()
          machine.start()
          # In the words of Doma's own screen. The console would ask for the passphrase, too.
          machine.wait_for_text("(?i)passphrase of the disk", timeout=PATIENCE)
          machine.screenshot("08-passphrase")
          machine.send_chars("${ofTheDisk}\n")
          sign_in("amber")
          wallpaper_is_there()
          photo("09-signed-in")

      with subtest("Everything is as on the computer that made the image"):
          machine.succeed("test ! -e /iso")
          assert "crypto_LUKS" in machine.succeed("lsblk --noheadings --output FSTYPE /dev/vda")
          programs_are_there()
          assert "Hello, world!" in amber("hello")
          machine.succeed("systemctl is-active cups.socket")
          assert amber("cat Documents/tips.txt Documents/private.txt") == "save often\na letter only for me\n"
          checksum = "${builtins.hashFile "sha256" ./lib/drive/assets/two-colors.png}"
          assert amber("sha256sum .config/doma/assets/two-colors.png").split()[0] == checksum
          assert amber("git -C .config/doma log --format=%s").strip() == "Install Doma"
          failed = machine.succeed("systemctl list-units --failed --no-legend --plain")
          assert not failed.strip(), failed
    '';
}
