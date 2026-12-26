# The dialog that asks for the passphrase of the disk (nix/splash), on a computer with a German keyboard: a wrong one, the
# right one, and then how bright its banner is until the greeter is there. No console may show in between.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  # On an American keyboard, `y` and `z` are the other way around, and `-` is where `/` is.
  passphrase = "zylinder-7";
  typed = "yzlinder/7";

  # Nothing is on it. It has to be opened before the computer goes on, and that is what this is about.
  locked = pkgs.runCommand "locked-disk" { nativeBuildInputs = [ pkgs.cryptsetup ]; } ''
    truncate --size=32M $out
    echo -n ${passphrase} | cryptsetup luksFormat --batch-mode --type luks2 --pbkdf argon2id --pbkdf-memory 65536 \
      --pbkdf-parallel 1 --pbkdf-force-iterations 4 --key-file - $out
  '';

  # What has to be on the display, pixel by pixel: the pictures of the theme on the grey of the dialog.
  expected =
    { boot, environment, ... }:
    pkgs.runCommand "expected" { nativeBuildInputs = [ pkgs.imagemagick ]; } ''
      mkdir $out
      own=${environment.etc."plymouth/doma".source}/100
      theme=${pkgs.lib.head boot.plymouth.themePackages}/share/plymouth/themes/doma/100
      for picture in $own/computer $own/keyboard $theme/ask; do
        magick $picture.png -background "#d4d0c8" -flatten -depth 8 $out/$(basename $picture).ppm
      done
    '';
in
{
  name = "doma-unlock";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      services.xserver.xkb = {
        layout = lib.mkForce "de,us";
        variant = lib.mkForce ",";
      };
      boot.initrd.luks.devices.doma.device = "/dev/disk/by-id/virtio-locked";
      # The driver wants to see every message of the kernel. Whoever sits here doesn't.
      boot.consoleLogLevel = lib.mkForce 3;
      virtualisation.qemu.drives = [
        {
          name = "locked";
          file = "${locked}";
          driveExtraOpts = {
            format = "raw";
            snapshot = "on";
          };
          deviceExtraOpts.serial = "locked";
        }
      ];
    };

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + ''


      def is_there(name: str, x: int, y: int) -> bool:
          """Whether this picture is in the dialog, pixel by pixel."""
          with open(f"${expected nodes.machine}/{name}.ppm", "rb") as file:
              _, size, _, wanted = file.read().split(b"\n", 3)
          width, height = (int(number) for number in size.split())
          return b"".join(part(x, y, width, height)) == wanted


      def note() -> bool:
          """Whether there is a balloon under the field."""
          rows = b"".join(part(100, 200, 280, 30))
          return sum(rows[at : at + 3] == bytes((0xFF, 0xFF, 0xE1)) for at in range(0, len(rows) - 2, 3)) > 1000


      machine.start()
      with subtest("It is night, and the disk is asked for in the words of the owner's keyboard"):
          until(lambda: is_there("ask", 20, 138), "nobody asks for the passphrase", PATIENCE.total_seconds())
          machine.screenshot("01-ask")
          assert is_there("computer", 96, 196), "the name of the computer is missing"
          assert is_there("keyboard", 20, 243), "the keyboard is missing"
          night = light()
          assert night < 60, night

      with subtest("A light goes on with each letter, and a wrong passphrase is said"):
          houses = part(20, 40, 60, 60)
          # On a busy computer, a letter typed in the first moment of the dialog can get lost. The next ones may not.
          begin = time.monotonic()


          def lit() -> bool:
              machine.send_chars("w")
              time.sleep(0.2)
              return part(20, 40, 60, 60) != houses


          until(lit, "no light went on", 5)
          machine.log(f"the keyboard was heard after {time.monotonic() - begin:.1f} s")
          machine.send_chars("rong")
          time.sleep(1)
          machine.screenshot("02-typed")
          assert not note()
          machine.send_chars("\n")
          until(note, "nobody says that it was wrong")
          machine.screenshot("03-wrong")
          assert part(20, 40, 60, 60) == houses, "a light is still on"
          machine.send_chars("x")
          until(lambda: not note(), "the balloon is still there")
          machine.send_key("backspace")

      with subtest("The right one opens the disk. It gets day, and stays so until the greeter is there"):
          machine.send_chars("${typed}\n")
          seen, begin = [], time.monotonic()
          while time.monotonic() - begin < 15:
              at = time.monotonic() - begin
              seen.append((round(at, 1), round(light())))
              if len(seen) % 6 == 0:
                  machine.screenshot(f"04-{len(seen):03}")
              time.sleep(0.1)
          machine.log(f"how bright it was: {seen}")
          greeter()
          machine.screenshot("05-greeter")
          day = light()
          machine.log(f"night {night:.0f}, greeter {day:.0f}")
          assert day > 250, "the banner of the greeter isn't where that of the splash was"
          # The display itself may need a moment when the greeter takes it over. A console in between takes far longer.
          brightest, dark_since = 0, None
          for at, bright in seen:
              if bright > brightest - 25:
                  brightest, dark_since = max(brightest, bright), None
                  continue
              dark_since = at if dark_since is None else dark_since
              assert at - dark_since < 0.5, f"it got dark again: {seen}"

      with subtest("Nothing went wrong"):
          failed = machine.succeed("systemctl list-units --failed --no-legend --plain")
          assert not failed.strip(), failed
          machine.succeed("test -e /dev/mapper/doma")
          assert machine.succeed("ls /run/doma-splash").split() == ["100.png"], "the size is a guess"
          machine.fail("journalctl --boot | grep -E 'plymouthd.*(segfault|dumped core)'")

      with subtest("It is night again when the computer goes down"):
          machine.succeed("systemctl --no-block poweroff")
          # It is off a few seconds later, so nothing that takes long can look at it.
          seen = []
          try:
              while len(seen) < 300:
                  # The dialog is smaller there.
                  seen.append(round(light(175)))
                  time.sleep(0.05)
          except OSError:
              pass
          assert any(0 < bright < 60 for bright in seen), f"it never got night: {seen}"
          machine.wait_for_shutdown(timeout=PATIENCE)
    '';
}
