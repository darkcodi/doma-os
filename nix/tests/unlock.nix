# The screen that asks for the passphrase of the disk (nix/splash), on a computer with a German keyboard: a wrong one, the
# right one, and then every picture until the greeter is there. Nothing may flash in between.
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


      machine.start()
      with subtest("It is night, and the disk is asked for in the words of the owner's keyboard"):
          machine.wait_for_text("(?i)passphrase of the disk", timeout=PATIENCE)
          machine.wait_for_text("German")
          night = light()
          assert 10 < night < 60, night
          machine.screenshot("01-ask")

      with subtest("A wrong passphrase is said"):
          machine.send_chars("wrong")
          machine.sleep(1)
          machine.screenshot("02-typed")
          machine.send_chars("\n")
          machine.wait_for_text("(?i)try again", timeout=PATIENCE)
          machine.screenshot("03-wrong")

      with subtest("The right one opens the disk. It gets day, and nothing flashes until the greeter is there"):
          machine.send_chars("${typed}\n")
          seen, begin = [], time.monotonic()
          while time.monotonic() - begin < 25:
              at = time.monotonic() - begin
              seen.append((round(at, 1), round(light())))
              if len(seen) % 6 == 0:
                  machine.screenshot(f"04-{len(seen):03}")
              time.sleep(0.1)
              if machine.connected is False and at > 12:
                  break
          machine.log(f"how bright it was: {seen}")
          greeter()
          machine.screenshot("05-greeter")
          day = light()
          machine.log(f"night {night:.0f}, greeter {day:.0f}")
          opened = [bright for _, bright in seen]
          darkest_after = 0
          for bright in opened:
              assert bright > darkest_after - 25, f"it got darker again: {seen}"
              darkest_after = max(darkest_after, bright)

      with subtest("Nothing went wrong"):
          failed = machine.succeed("systemctl list-units --failed --no-legend --plain")
          assert not failed.strip(), failed
          machine.succeed("test -e /dev/mapper/doma")
          machine.fail("journalctl --boot | grep -E 'plymouthd.*(segfault|dumped core)'")

      with subtest("It is night again when the computer goes down"):
          machine.succeed("systemctl --no-block poweroff")
          machine.wait_for_text("(?i)shutting down", timeout=PATIENCE)
          machine.screenshot("06-shutting-down")
          machine.wait_for_shutdown(timeout=PATIENCE)
    '';
}
