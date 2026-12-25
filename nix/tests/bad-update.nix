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
  updates = import ./lib/updates.nix { inherit inputs pkgs doma; };
in
{
  name = "doma-bad-update";
  inherit (updates) nodes;

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + updates.script nodes
    + ''


      with subtest("A version is good once its greeter has shown itself"):
          first_version_proves_itself()

      fill("/home/amber/Sample", "Sample")
      keep("~/Sample")
      [sample] = look("/home/amber/Sample")
      assert sample

      with subtest("Test 14: an update whose greeter doesn't start gives way after three tries"):
          install(bad)
          tries_are({1: "", 2: "+3"})
          gives_way(2, {1: ""})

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
