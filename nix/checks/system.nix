# The system around Doma's programs: signing in, system state on a clean root, and what a session can rely on. What happens
# to kept folders and in a power cut is in `nix/tests`.
{ vm, pkgs, ... }:
let
  # A password that is as awkward as passwords can be, and a key that only this machine has.
  wifi = " a\\b $HOME;c";
  secrets = pkgs.runCommand "secrets" { nativeBuildInputs = [ pkgs.age ]; } ''
    mkdir $out
    age-keygen -o $out/key
    printf %s ${pkgs.lib.escapeShellArg wifi} | age -r "$(age-keygen -y $out/key)" -o $out/home.age
  '';
in
{
  name = "doma-system";
  nodes.machine =
    { lib, ... }:
    {
      imports = [ vm ];
      doma.setup = lib.mkForce (
        lib.importJSON ./setup.json
        // {
          wifi = [
            {
              name = "Home; sweet \\ home";
              password = "home";
            }
            { name = "Café"; }
            {
              name = "Office";
              password = "not-opened-yet";
            }
          ];
        }
      );
      doma.passwords = {
        list = {
          identity = "${secrets}/key";
          secrets.home = "home.age";
          locked = [ "not-opened-yet" ];
        };
        file = name: "${secrets}/${name}";
      };
      # A greeter for a terminal, so that this test is about the system alone.
      services.greetd.settings.default_session.command =
        "${pkgs.greetd}/bin/agreety --cmd /run/current-system/sw/bin/bash";
      environment.systemPackages = [
        pkgs.jq
        pkgs.libsecret
      ];
    };

  testScript = ''
    def as_owner(command: str) -> str:
        return f"runuser -u amber -- bash -c {repr(command)}"


    def nothing_failed() -> None:
        failed = machine.succeed("systemctl --failed --no-legend --plain")
        assert failed == "", failed


    machine.start()
    machine.wait_for_unit("multi-user.target")

    with subtest("Every part of the system starts"):
        nothing_failed()

    with subtest("Doma's programs know what this system is"):
        machine.succeed("jq -e '.owner == \"amber\" and .uid == 1000 and .computer == \"vm\"' /etc/doma/system.json")
        machine.succeed("jq -e '.schema == 1' /run/current-system/doma/setup.json")
        assert "Doma OS" in machine.succeed("cat /etc/os-release")

    with subtest("Both helpers answer, and refuse everyone but the owner"):
        for name, method in [("Folders", "List"), ("Activation", "Generations")]:
            call = f"busctl --system call os.doma.{name} /os/doma/{name} os.doma.{name}1 {method}"
            machine.succeed(as_owner(call))
            answer = machine.fail(f"runuser -u nobody -- {call} 2>&1")
            assert "amber" in answer or "owner" in answer, answer

    with subtest("Previous roots are nobody's business, and nothing in them can be run or changed"):
        machine.fail(as_owner("ls /run/doma"))
        options = machine.succeed("findmnt -no OPTIONS /run/doma/old-roots").strip().split(",")
        assert {"ro", "nosuid", "nodev", "noexec"} <= set(options), options

    with subtest("systemd makes no subvolumes inside the root, which could then not be erased"):
        assert machine.succeed("btrfs subvolume list -o /") == ""

    with subtest("The greeter keeps no passwords of apps"):
        greeter = "systemctl --user --machine=greeter@.host is-active"
        machine.wait_until_succeeds(f"{greeter} default.target")
        machine.fail(f"{greeter} oo7-daemon.service")

    with subtest("The owner signs in with the password from persistent storage"):
        machine.wait_until_tty_matches("1", "login:")
        machine.send_chars("amber\n")
        machine.wait_until_tty_matches("1", "Password:")
        machine.send_chars("amber\n")
        machine.wait_until_succeeds("loginctl list-sessions --json=short | jq -e 'any(.user == \"amber\" and .seat == \"seat0\")'")

    with subtest("Nothing asks for a password after that"):
        machine.succeed(as_owner("sudo -n true"))
        machine.succeed(as_owner("pkcheck --action-id org.freedesktop.login1.reboot --process $$"))
        machine.fail("runuser -u nobody -- sudo -n true")

    with subtest("What belongs to a session is there"):
        user = "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 "
        machine.succeed(user + "systemctl --user cat doma-session.target doma-profile-service.service")
        machine.succeed(user + "systemctl --user start pipewire.service")

    with subtest("Without a terminal, no program claims to open one"):
        machine.fail("test -e /run/current-system/sw/bin/xdg-terminal-exec")

    session = "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus "

    with subtest("Apps can store passwords, and signing in opens the place for them"):
        machine.succeed(f"printf sesame | timeout 20 {session} secret-tool store --label=Mail account mail")
        assert machine.succeed(f"timeout 20 {session} secret-tool lookup account mail") == "sesame"

    with subtest("It also opens after the password has changed"):
        # As its owner does it, in the terminal of the session.
        machine.send_chars("passwd; echo status $?\n")
        machine.wait_until_tty_matches("1", "(?i)current.*password:")
        machine.send_chars("amber\n")
        machine.wait_until_tty_matches("1", "(?i)new password:")
        machine.send_chars("correct horse battery\n")
        machine.wait_until_tty_matches("1", "(?i)retype.*password:")
        machine.send_chars("correct horse battery\n")
        machine.wait_until_tty_matches("1", "status 0")
        machine.wait_until_succeeds(
            "test \"$(cat /persistent/doma/accounts/amber.hash)\" = \"$(getent shadow amber | cut -d: -f2)\""
        )
        machine.succeed("loginctl terminate-user amber")
        machine.wait_until_fails("systemctl is-active user@1000.service")
        machine.wait_until_tty_matches("1", "login:")
        machine.send_chars("amber\n")
        machine.wait_until_tty_matches("1", "Password:")
        machine.send_chars("correct horse battery\n")
        machine.wait_until_succeeds("systemctl is-active user@1000.service", timeout=60)
        machine.wait_until_succeeds(f"test \"$(timeout 20 {session} secret-tool lookup account mail)\" = sesame")

    with subtest("Wi-Fi networks of the profile are known, with their passwords"):
        password = machine.succeed("nmcli -s -g 802-11-wireless-security.psk connection show 'Home; sweet \\ home'")
        assert password.rstrip("\n").replace("\\\\", "\\") == ${builtins.toJSON wifi}, password
        names = machine.succeed("nmcli -e no -g NAME connection show").splitlines()
        assert "Café" in names and "Office" not in names, names
        machine.fail(as_owner("cat /run/NetworkManager/system-connections/doma-1.nmconnection"))
        machine.fail(as_owner("cat /run/agenix/home"))

    with subtest("Nix waits for everybody else"):
        machine.succeed("systemctl start nix-daemon.service")
        policy = machine.succeed("chrt -p $(systemctl show -P MainPID nix-daemon.service)")
        assert "SCHED_IDLE" in policy, policy
        assert machine.succeed("systemctl show -P MemoryHigh nix-daemon.service").strip() != "infinity"

    with subtest("A new password lasts"):
        machine.succeed("echo 'amber:a new one' | chpasswd")
        machine.wait_until_succeeds(
            "test \"$(cat /persistent/doma/accounts/amber.hash)\" = \"$(getent shadow amber | cut -d: -f2)\""
        )
        assert machine.succeed("stat -c %U:%a /persistent/doma/accounts/amber.hash").strip() == "root:600"
        password = machine.succeed("getent shadow amber | cut -d: -f2")

    identity = machine.succeed("cat /etc/machine-id")
    users = machine.succeed("getent passwd | sort")
    machine.succeed("logger -t doma-test 'before the restart'; touch /etc/lost /lost; journalctl --sync")
    machine.shutdown()
    machine.start()
    machine.wait_for_unit("multi-user.target")

    with subtest("After a restart, the root is empty and the system is the same"):
        machine.fail("ls /lost")
        machine.fail("ls /etc/lost")
        assert machine.succeed("cat /etc/machine-id") == identity
        assert machine.succeed("getent passwd | sort") == users
        assert machine.succeed("getent shadow amber | cut -d: -f2") == password
        assert machine.succeed("stat -c %U:%a /home/amber").strip() == "amber:700"
        machine.succeed("journalctl -b -1 -t doma-test | grep -F 'before the restart'")
        nothing_failed()
  '';
}
