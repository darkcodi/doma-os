# The screen that asks for the passphrase of the disk (nix/splash), on a computer with a German keyboard: a wrong one, the
# right one, and then how bright it is until the greeter is there. No console may show in between.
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
in
{
  name = "doma-unlock";
  enableOCR = true;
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
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + ''


      def light() -> float:
          """How bright the display is, from 0 to 255."""
          _, found = pixels()
          some = found[:: 3 * 331 + 1]
          return sum(some) / max(1, len(some))


      def note() -> bool:
          """Whether there is a yellow note under the field. Its words are too small for a program that reads pictures."""
          _, found = pixels()
          yellow = sum(found[at : at + 3] == bytes((0xFF, 0xCA, 0x1C)) for at in range(0, len(found) - 2, 3))
          return yellow > 1000


      def name_is_there() -> bool:
          """Whether something is written at the bottom right. It is night there, and the words are nearly white."""
          size, found = pixels()
          width, height = (int(number) for number in size.split())
          rows = (found[(row * width + width - 120) * 3 : (row + 1) * width * 3] for row in range(height - 45, height))
          return sum(value > 180 for row in rows for value in row) > 30


      def until(what: bool, seconds: float = 20) -> None:
          end = time.monotonic() + seconds
          while note() != what:
              assert time.monotonic() < end, f"the note is {'missing' if what else 'still there'}"
              time.sleep(0.1)


      machine.start()
      with subtest("It is night, and the disk is asked for in the words of the owner's keyboard"):
          machine.wait_for_text("(?i)passphrase of the disk", timeout=PATIENCE)
          machine.wait_for_text("German", timeout=PATIENCE)
          assert name_is_there(), "the name of the computer is missing at the bottom right"
          night = light()
          assert 10 < night < 60, night
          machine.screenshot("01-ask")

      with subtest("A wrong passphrase is said"):
          machine.send_chars("wrong")
          time.sleep(1)
          machine.screenshot("02-typed")
          assert not note()
          machine.send_chars("\n")
          until(True)
          machine.screenshot("03-wrong")
          machine.send_chars("x")
          until(False)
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
          machine.fail("journalctl --boot | grep -E 'plymouthd.*(segfault|dumped core)'")

      with subtest("It is night again when the computer goes down"):
          machine.succeed("systemctl --no-block poweroff")
          # It is off a few seconds later, so nothing that takes long can look at it.
          seen = []
          try:
              while len(seen) < 300:
                  seen.append(round(light()))
                  time.sleep(0.05)
          except OSError:
              pass
          assert any(abs(bright - night) < 6 for bright in seen), f"it never got night: {seen}"
          machine.wait_for_shutdown(timeout=PATIENCE)
    '';
}
