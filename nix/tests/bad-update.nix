# Acceptance tests 14 and 15 in docs/TESTING.md: "Bad update" and "Back past a kept folder". A version whose greeter never
# shows itself gives way to the one before, without anybody at the computer. And whichever version is started, a folder
# that was kept in another one is there.
{
  inputs,
  pkgs,
  doma,
  ...
}:
let
  # What the greeter tells the system once it has drawn its first frame. It stands in for it, because these tests are about
  # starting, and signing in has a test of its own.
  greeter =
    script:
    { lib, ... }:
    {
      services.greetd.settings.default_session.command = lib.mkForce (
        pkgs.writeShellScript "greeter-of-the-test" script
      );
    };
  good = greeter ''
    touch /run/doma-greeter/ready
    exec ${pkgs.coreutils}/bin/sleep infinity
  '';
  # Ends at once, again and again.
  bad = greeter "exit 1";
  computer =
    { lib, ... }:
    {
      imports = [
        inputs.self.nixosModules.default
        ../example.nix
        ../image.nix
        ./lib
        ./lib/whole-disk.nix
      ];
      doma = {
        package = doma;
        # Only needed to work out another version.
        sources = lib.mkForce [ ];
      };
    };
in
{
  name = "doma-bad-update";
  nodes = {
    machine =
      { nodes, ... }:
      {
        imports = [
          computer
          good
        ];
        # Both updates are on the disk already, as they are once a build is done.
        system.extraDependencies = [
          nodes.bad.system.build.toplevel
          nodes.newer.system.build.toplevel
        ];
      };
    # These two are only versions for the disk of `machine`, so nobody has to make disks for them.
    bad =
      { lib, ... }:
      {
        imports = [
          computer
          bad
        ];
        virtualisation.qemu.drives = lib.mkForce [ ];
        # Three starts of a minute and a half each prove nothing more than three short ones.
        systemd.services.doma-greeter-ready.serviceConfig.TimeoutStartSec = lib.mkForce 15;
      };
    newer =
      { lib, ... }:
      {
        imports = [
          computer
          good
        ];
        virtualisation.qemu.drives = lib.mkForce [ ];
        environment.etc."newer".text = "yes";
      };
  };

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + ''


      good = "${nodes.machine.system.build.toplevel}"
      bad = "${nodes.bad.system.build.toplevel}"
      newer = "${nodes.newer.system.build.toplevel}"
      profile = "/nix/var/nix/profiles/system"


      def running() -> str:
          return machine.succeed("readlink -f /run/current-system").strip()


      def boot_menu() -> dict[int, tuple[str, str]]:
          """By generation: the ID of its entry, and what the name says about its starts. `+3` has three tries left,
          `+1-2` has one left and failed twice, and an entry without anything is good."""
          menu = {}
          for line in machine.succeed("cd /boot/loader/entries && grep -H '^version ' *.conf").splitlines():
              found = re.match(r"([^+:]+?)(\+[0-9-]+)?\.conf:version .*?Generation (\d+)", line)
              assert found, line
              menu[int(found.group(3))] = (found.group(1), found.group(2) or "")
          return menu


      def tries_are(expected: dict[int, str]) -> None:
          found = {generation: counter for generation, (_, counter) in sorted(boot_menu().items())}
          assert found == expected, f"the boot menu has {found} and not {expected}"


      def generations() -> dict[int, tuple[bool, bool]]:
          """What Doma lists as versions: whether each is the running one, and the one that was started."""
          found = json.loads(call("Generations", helper="Activation"))
          return {entry["number"]: (entry["current"], entry["booted"]) for entry in found}


      def install(system: str) -> None:
          """A version whose build is done. Doma's helper makes it the one for the next start."""
          before = machine.succeed(f"readlink {profile}").strip().split("-")[1]
          machine.succeed(f"nix-env -p {profile} --set {system}")
          number = machine.succeed(f"readlink {profile}").strip().split("-")[1]
          machine.succeed(f"nix-env -p {profile} --switch-generation {before}")
          call("GoTo", "ts", number, "next-boot", helper="Activation")
          assert machine.succeed(f"readlink -f {profile}").strip() == system


      def restart_and_connect() -> None:
          # Without waiting for an answer: the shell may be gone before it can give one.
          machine.execute("systemctl --no-block reboot", check_return=False, check_output=False)
          machine.connected = False
          machine.connect()


      def marked_good() -> None:
          machine.wait_for_unit("boot-complete.target")
          machine.wait_until_succeeds("! ls /boot/loader/entries | grep -F -- +", timeout=PATIENCE)


      machine.start(allow_reboot=True)

      with subtest("A version is good once its greeter has shown itself"):
          started(empty_roots=1)
          assert running() == good
          marked_good()
          # The entry was written while the disk was made, and names the ID that the machine had there. The first change of
          # the menu writes it again, as a version that has to prove itself once more.
          call("GoTo", "ts", "1", "next-boot", helper="Activation")
          restart_and_connect()
          started()
          marked_good()
          tries_are({1: ""})

      fill("/home/amber/Sample", "Sample")
      keep("~/Sample")
      [sample] = look("/home/amber/Sample")
      assert sample

      with subtest("Test 14: an update whose greeter doesn't start gives way after three tries"):
          install(bad)
          tries_are({1: "", 2: "+3"})
          machine.succeed("sync")
          for failed, counter in [(0, "+2-1"), (1, "+1-2"), (2, "+0-3")]:
              restart_and_connect() if failed == 0 else machine.connect()
              assert running() == bad, f"try {failed + 1} started {running()}"
              tries_are({1: "", 2: counter})
              # Nobody is at the computer. It restarts by itself.
              machine.wait_for_console_text("The greeter didn't start with this version", timeout=PATIENCE)
              machine.connected = False
          machine.connect()
          started(empty_roots=3)
          assert running() == good, f"after three tries: {running()}"

      with subtest("The newer version is still there to look at, and isn't tried again"):
          assert machine.succeed(f"readlink -f {profile}").strip() == bad
          assert generations() == {2: (False, False), 1: (True, True)}
          tries_are({1: "", 2: "+0-3"})
          same(sample, look("/home/amber/Sample")[0], "after going back")
          restart_and_connect()
          started()
          assert running() == good
          # A version that was good before is never checked again, so it can't restart the computer forever.
          machine.succeed("systemctl is-system-running --wait || true")
          assert machine.succeed("systemctl show -P ActiveState doma-boot-failed.service").strip() == "inactive"

      with subtest("Test 15: a folder that was kept in a newer version is there in an older one"):
          install(newer)
          restart_and_connect()
          started()
          assert running() == newer
          machine.wait_until_succeeds("systemctl is-active systemd-bless-boot.service", timeout=PATIENCE)
          tries_are({1: "", 2: "+0-3", 3: ""})
          fill("/home/amber/Later", "Later")
          keep("~/Later")
          [later] = look("/home/amber/Later")
          assert later
          # What choosing it in the boot menu does.
          machine.succeed(f"bootctl set-oneshot {boot_menu()[1][0]}.conf")
          restart_and_connect()
          started()
          assert running() == good
          assert generations() == {3: (False, False), 2: (False, False), 1: (True, True)}
          assert kept() == ["~/Sample", "~/Later"]
          same(later, look("/home/amber/Later")[0], "in the version from before")
          same(sample, look("/home/amber/Sample")[0], "in the version from before")
          amber("echo written in the older version > Later/older.txt")

      with subtest("And back in the newer one"):
          restart_and_connect()
          started()
          assert running() == newer
          assert amber("cat Later/older.txt") == "written in the older version\n"
          amber("rm Later/older.txt")
          same(later, look("/home/amber/Later")[0], "back in the newer version", folder_times=False)

      with subtest("With no version left to go to, the computer doesn't restart forever"):
          for name, counter in boot_menu().values():
              if not counter:
                  machine.succeed(f"cd /boot/loader/entries && mv {name}.conf {name}+0-3.conf")
          machine.succeed(f"bootctl set-oneshot {boot_menu()[2][0]}.conf && sync")
          restart_and_connect()
          assert running() == bad
          machine.wait_for_console_text("this version stays, because its state is dirty", timeout=PATIENCE)
          same(sample, look("/home/amber/Sample")[0], "in a version without a greeter")
    '';
}
