# Acceptance tests 29 and 30 in docs/TESTING.md, "One profile, two computers" and "Files that follow you", and what 20
# says about secrets without the installer.
#
# `desktop` and `thinkpad` build and switch by themselves, like a real computer. `attic` comes third. It holds the bare
# repository as well, and is the Git host that the others reach with their own SSH keys.
{
  inputs,
  pkgs,
  lib,
  vm,
  desktop,
  ...
}:
let
  installed =
    computer:
    import ./lib/installed.nix {
      inherit
        inputs
        pkgs
        desktop
        computer
        ;
      apps = [
        "foot"
        "tree"
      ];
    };
in
{
  name = "doma-two-computers";
  nodes = {
    desktop = installed "desktop";
    thinkpad = installed "thinkpad";
    attic = {
      imports = [
        vm
        ./lib
      ];
      doma = {
        computer = lib.mkForce "attic";
        # What the installer finds out about a computer.
        recorded."hardware.json" = builtins.toFile "hardware.json" (
          builtins.toJSON {
            computer = "attic";
            hardware.platform = pkgs.stdenv.hostPlatform.system;
          }
        );
        package = lib.mkForce (
          import ./lib/seen.nix {
            inherit pkgs;
            doma = desktop;
          }
        );
      };
      environment.systemPackages = [ pkgs.git ];
      services.openssh = {
        enable = true;
        authorizedKeysFiles = lib.mkForce [ "/run/git-keys" ];
      };
      users.groups.git = { };
      users.users.git = {
        isSystemUser = true;
        group = "git";
        useDefaultShell = true;
      };
    };
  };

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      import struct
      import zlib
      machine = desktop


      # --- Three computers


      def at(computer: Any) -> None:
          """From here on, everything happens on this one."""
          global machine
          machine = computer


      def join_the_network(number: int) -> None:
          """The system on an installed disk knows nothing of the test driver, so it gets its address like on a desk."""
          machine.wait_for_unit("NetworkManager.service")
          mac = f"52:54:00:12:01:{number:02x}"
          device = machine.succeed(f"grep -l {mac} /sys/class/net/*/address").split("/")[4]
          machine.succeed(
              f"nmcli connection add type ethernet ifname {device} con-name lan ipv4.method manual"
              f" ipv4.addresses 192.168.1.{number}/24 ipv6.method disabled && nmcli connection up lan"
          )


      # --- The doma command, as amber types it


      def terminal(words: str) -> str:
          bus = "HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
          return f"cd /home/amber && runuser -u amber -- env {bus} doma --json {words}"


      def doma(words: str, patience: timedelta = PATIENCE) -> Any:
          answer = machine.succeed(terminal(words), timeout=patience)
          return json.loads(answer) if answer.strip() else None


      def doma_says_no(words: str) -> str:
          return machine.fail(terminal(words) + " 2>&1", timeout=PATIENCE)


      def doma_asks(words: str, patience: int = SOON) -> Any:
          """The same, for something that Doma asks about before a program from outside may do it."""
          machine.succeed(f"rm -f /tmp/said /tmp/code; ({terminal(words)} > /tmp/said 2> /tmp/why; echo $? > /tmp/code) >&2 &")
          click("confirm", id="confirm.allow")
          machine.wait_until_succeeds("test -s /tmp/code", timeout=timedelta(seconds=patience))
          assert machine.succeed("cat /tmp/code").strip() == "0", machine.succeed("cat /tmp/said /tmp/why")
          return json.loads(machine.succeed("cat /tmp/said"))


      def profile_says(method: str) -> str:
          answer = in_session(f"busctl --user --json=short call os.doma.Profile /os/doma/Profile os.doma.Profile1 {method}")
          said: str = json.loads(answer)["data"][0]
          return said


      def profile_service(method: str) -> Any:
          return json.loads(profile_says(method))


      def show_git_host_the_key() -> None:
          """What people do on the page of their Git host."""
          key = profile_says("GitKey")
          attic.succeed(f"echo {shlex.quote(key)} >> /run/git-keys")


      def save_and_push(message: str) -> None:
          doma(f"profile commit -m {shlex.quote(message)}")
          doma("profile push")


      def get_changes(*answers: str) -> Any:
          doma("profile look")
          return doma("profile get-changes " + " ".join(f"--answer {answer}" for answer in answers))


      def in_profile(path: str) -> str:
          return machine.succeed(f"cat /home/amber/.config/doma/{path}")


      def settings_page(page: str) -> None:
          open_app("settings")
          click("settings", id=f"settings.page.{page}")


      def words_in(window: str) -> list[str]:
          """Everything that can be read in a window, from top to bottom."""
          found = []

          def read(node: Any) -> None:
              if isinstance(node, dict):
                  if isinstance(node.get("name"), str) and node["name"]:
                      found.append(node["name"])
                  for part in node.values():
                      read(part)
              elif isinstance(node, list):
                  for part in node:
                      read(part)

          read(screen({"do": "tree", "window": window})[0])
          return found


      REPOSITORY = "ssh://git@192.168.1.1/srv/profile.git"


      def wait_until_gone(window: str, **target: Any) -> None:
          screen({"do": "wait", "target": {"window": window, **target}, "until": {"gone": True}, "timeout-ms": SOON * 1000})


      def paint(path: str) -> None:
          """A picture with a few hundred colors."""
          side = 64
          lines = b"".join(b"\0" + bytes(v for x in range(side) for v in (x * 4, y * 4, 128)) for y in range(side))

          def chunk(kind: bytes, data: bytes) -> bytes:
              return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

          header = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
          png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(lines)) + chunk(b"IEND", b"")
          amber(f"mkdir -p {os.path.dirname(path)} && echo {base64.b64encode(png).decode()} | base64 -d > {path}")


      SECRET = "only-for-my-computers"
      SECOND_SECRET = "changed-after-the-attic"


      start_all()
      for number, computer in enumerate([attic, desktop, thinkpad], 1):
          at(computer)
          folders_shown()
          if computer != attic:
              join_the_network(number)
      attic.succeed(
          "install -d -o git -g git /srv && runuser -u git -- git init --quiet --bare --initial-branch=main /srv/profile.git",
          "touch /run/git-keys",
      )
      attic.wait_for_unit("sshd.service")

      with subtest("The desktop starts a profile and pushes it"):
          at(desktop)
          start_fresh()
          doma(f"profile set git.private {REPOSITORY}")
          show_git_host_the_key()
          save_and_push("Where the profile is")
          assert doma("status")["unpushed"] == [], doma("status")

      with subtest("The desktop gets a recovery key, so that it can keep secrets"):
          settings_page("computers")
          click("settings", id="settings.computer.recovery-key")
          click("settings", id="settings.recovery.next")
          shows("settings", {"name": "Write these words down, in this order."}, id="settings.recovery.step")
          photo("01-recovery-key")
          read = words_in("settings")
          recovery_key = " ".join(read[read.index(str(number)) + 1] for number in range(1, 25))
          click("settings", id="settings.recovery.next")
          shows("settings", {"focused": True}, id="settings.recovery.typed")
          machine.send_chars(recovery_key + "\n")
          click("settings", id="settings.recovery.done")
          assert profile_service("Access") == {"state": "allowed"}
          save_and_push("A recovery key")

      with subtest("The thinkpad joins with the same profile"):
          at(thinkpad)
          sign_in()
          show_git_host_the_key()
          opened = doma(f"profile open {REPOSITORY}")
          doma_asks(f"profile use {opened['snapshot']}", patience=BUILD)
          assert [found["name"] for found in profile_service("Computers")] == ["desktop", "thinkpad"]
          assert profile_service("Access")["state"] == "asking"
          save_and_push("The thinkpad")

      with subtest("The desktop shows the code of the thinkpad, and Allow lets it in"):
          settings_page("computers")
          code = shows("settings", id="settings.computer.own-code")["value"]
          photo("02-thinkpad-asks")
          at(desktop)
          get_changes()
          settings_page("computers")
          assert shows("settings", id="settings.computer.code")["value"] == code
          photo("03-desktop-is-asked")
          click("settings", id="settings.computer.allow")
          wait_until_gone("settings", id="settings.computer.code")
          save_and_push("Let the thinkpad in")
          at(thinkpad)
          get_changes()
          assert profile_service("Access") == {"state": "allowed"}

      with subtest("On the desktop: apps, a shortcut, files and a folder"):
          at(desktop)
          doma("profile add software.apps tree --here")
          doma("profile add software.apps foot")
          doma("profile add shortcut Super+B --open foot")
          amber("mkdir -p .aws Projects/film Sample && echo 'buy milk' > notes.txt && echo 'first cut' > Projects/film/a.txt")
          amber(f"echo {SECRET} > .aws/credentials && chmod 600 .aws/credentials && echo hello > Sample/kept.txt")
          doma("include notes.txt")
          doma("include --encrypted .aws/credentials")
          doma("include --here Projects/film")
          doma("profile keep Sample")
          save_and_push("What the desktop has")

      with subtest("On the thinkpad: another wallpaper, only there. Its push finds the newer versions first"):
          at(thinkpad)
          paint("/home/amber/.config/doma/assets/harbor.png")
          doma("""profile set --here appearance.wallpaper '{ file = "assets/harbor.png", fit = "fill" }'""")
          doma("profile commit -m Harbor")
          said = doma_says_no("profile push")
          assert "newer" in said, said
          get_changes()
          doma("profile push")
          at(desktop)
          get_changes()

      with subtest("Both have what is for both, and each has its own"):
          for computer, apps in ((desktop, ["foot", "tree"]), (thinkpad, ["foot"])):
              at(computer)
              setup = doma("profile show")
              assert sorted(setup["software"]["apps"]) == apps, setup["software"]
              assert [shortcut["keys"] for shortcut in setup["shortcut"]] == ["Super+B"], setup["shortcut"]
              assert machine.succeed("cat /home/amber/notes.txt") == "buy milk\n"
              assert machine.succeed("cat /home/amber/.aws/credentials") == f"{SECRET}\n"
              assert machine.succeed("stat -c %U:%a /home/amber/.aws/credentials") == "amber:600\n"
              wallpaper = setup["appearance"].get("wallpaper")
              assert (wallpaper or {}).get("file") == (None if computer == desktop else "assets/harbor.png"), wallpaper
          machine.fail("test -e /home/amber/Projects/film")
          assert "~/Sample" in kept(), kept()

      with subtest("The repository has the text as it is, and nobody can read the credentials in it"):
          everything = (
              "runuser -u git -- git -C /srv/profile.git cat-file --batch-all-objects --batch-check='%(objectname)' |"
              " runuser -u git -- git -C /srv/profile.git cat-file --batch"
          )
          attic.succeed(f"{everything} | grep -aF 'buy milk'")
          attic.fail(f"{everything} | grep -aF {SECRET}")

      with subtest("Each computer builds its own system, and the apps are where they should be"):
          for computer in (desktop, thinkpad):
              at(computer)
              doma("profile build", timedelta(seconds=BUILD))
              doma_asks("profile activate", patience=BUILD)
              machine.succeed("test -x /run/current-system/sw/bin/foot")
              assert pending() == [], pending()
          machine.fail("test -e /run/current-system/sw/bin/tree")
          desktop.succeed("test -x /run/current-system/sw/bin/tree")
          machine.send_key("meta_l-b")
          wait_for_window("foot")
          photo("04-thinkpad")

      with subtest("Both change the same setting and the same file, and Doma asks which one to keep"):
          at(desktop)
          doma("profile set night-light.warmth 3000")
          amber("echo 'buy bread' > notes.txt")
          save_and_push("Warm")
          at(thinkpad)
          doma("profile set night-light.warmth 5000")
          amber("echo 'buy oats' > notes.txt")
          doma("profile commit -m Cold")
          doma("profile look")
          questions = {question["here"]: question for question in doma("profile incoming")["questions"]}
          assert len(questions) == 2, questions
          assert {question["from"] for question in questions.values()} == {"desktop"}, questions
          before = in_profile("doma.toml")
          assert "both computers" in doma_says_no("profile get-changes")
          assert in_profile("doma.toml") == before
          answers = [f"{q['id']}={'here' if 'notes' in q['about'] else 'there'}" for q in questions.values()]
          get_changes(*answers)
          assert doma("profile get night-light.warmth") == 3000
          assert machine.succeed("cat /home/amber/notes.txt") == "buy oats\n"
          doma("profile push")
          at(desktop)
          get_changes()
          assert machine.succeed("cat /home/amber/notes.txt") == "buy oats\n"

      with subtest("The desktop stops keeping a folder, and the thinkpad still has it, with its files"):
          at(thinkpad)
          amber("echo mine > Sample/here.txt")
          at(desktop)
          doma("profile stop-keeping Sample")
          save_and_push("Without Sample")
          at(thinkpad)
          get_changes()
          assert "~/Sample" in in_profile("hosts/thinkpad/doma.toml")
          assert "~/Sample" not in in_profile("doma.toml")
          assert "~/Sample" in kept(), kept()
          assert machine.succeed("cat /home/amber/Sample/here.txt") == "mine\n"
          save_and_push("Sample stays here")

      with subtest("A share from the thinkpad has the setup of that computer, and no names of computers"):
          doma_asks("profile share --form folder --to /home/amber/shared --yes")
          shared = machine.succeed("cat /home/amber/shared/doma.toml")
          assert '"foot"' in shared and '"tree"' not in shared and "assets/harbor.png" in shared, shared
          machine.fail("grep -rwiE 'thinkpad|attic|hosts' /home/amber/shared")
          machine.fail("find /home/amber/shared | grep -E 'hosts|secrets|credentials'")
          machine.fail(f"grep -rF {SECRET} /home/amber/shared")

      with subtest("A third computer has the profile, and can't read the credentials"):
          at(attic)
          sign_in()
          show_git_host_the_key()
          opened = doma(f"profile open {REPOSITORY}")
          job = doma_asks(f"profile use {opened['snapshot']} --no-wait")["job"]
          machine.wait_until_succeeds("test -e /home/amber/notes.txt", timeout=PATIENCE)
          # This one has nothing on its disk to build a system from.
          in_session(f"busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Cancel s {job}")
          assert machine.succeed("cat /home/amber/notes.txt") == "buy oats\n"
          machine.fail("test -e /home/amber/.aws/credentials")
          code = profile_service("Access")["code"]
          save_and_push("The attic")
          get_changes()
          machine.fail("test -e /home/amber/.aws/credentials")

      with subtest("The thinkpad compares the code and allows it"):
          at(thinkpad)
          get_changes()
          settings_page("computers")
          assert shows("settings", id="settings.computer.code")["value"] == code
          click("settings", id="settings.computer.allow")
          wait_until_gone("settings", id="settings.computer.code")
          save_and_push("Let the attic in")
          at(attic)
          get_changes()
          assert machine.succeed("cat /home/amber/.aws/credentials") == f"{SECRET}\n"

      with subtest("The desktop removes the third computer, which can't read what is written after that"):
          at(desktop)
          get_changes()
          settings_page("computers")
          click("settings", id="settings.computer.attic")
          click("settings", id="settings.computer.remove")
          photo("05-remove-a-computer")
          click("settings", id="settings.computer.remove.confirm")
          wait_until_gone("settings", id="settings.computer.attic")
          machine.fail("test -e /home/amber/.config/doma/hosts/attic")
          amber(f"echo {SECOND_SECRET} > .aws/credentials")
          save_and_push("Without the attic")
          at(attic)
          get_changes()
          assert profile_service("Access") == {"state": "not-allowed"}
          assert machine.succeed("cat /home/amber/.aws/credentials") == f"{SECRET}\n"
          at(thinkpad)
          get_changes()
          assert machine.succeed("cat /home/amber/.aws/credentials") == f"{SECOND_SECRET}\n"

      with subtest("The recovery key opens the secrets without another computer"):
          at(attic)
          settings_page("computers")
          click("settings", id="settings.computer.recovery-key")
          shows("settings", {"focused": True}, id="settings.recovery.typed")
          machine.send_chars(recovery_key + "\n")
          click("settings", id="settings.recovery.done")
          assert profile_service("Access") == {"state": "allowed"}
          machine.wait_until_succeeds(f"grep -Fx {SECOND_SECRET} /home/amber/.aws/credentials", timeout=PATIENCE)
    '';
}
