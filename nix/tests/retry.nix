# What the activation helper does with versions that the boot menu knows: one that used up its tries is chosen again, a good
# one is switched to at once and back, and old ones are tidied away. The boot menu has to follow each time.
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
  name = "doma-retry";
  inherit (updates) nodes;

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + updates.script nodes
    + ''


      def go_to(generation: int, when: str) -> None:
          call("GoTo", "ts", str(generation), when, helper="Activation")


      first_version_proves_itself()
      install(bad)
      gives_way(2, {1: ""})

      with subtest("A version that used up its tries gets new ones when it is chosen again"):
          go_to(2, "next-boot")
          # Under a new number, because the boot menu goes on skipping the old entry.
          assert generations() == {4: (False, False), 2: (False, False), 1: (True, True)}, generations()
          tries_are({1: "", 2: "+0-3", 4: "+3"})
          gives_way(4, {1: "", 2: "+0-3"})

      with subtest("A good version is switched to at once, without a restart"):
          machine.succeed(f"nix-env -p {profile} --set {newer}")
          machine.succeed(f"nix-env -p {profile} --switch-generation 1")
          go_to(5, "now")
          assert running() == newer
          assert machine.succeed("cat /etc/newer") == "yes"
          assert machine.succeed(f"readlink -f {profile}").strip() == newer
          tries_are({1: "", 2: "+0-3", 4: "+0-3", 5: "+3"})

      with subtest("Tidying removes old versions, and their entries in the boot menu"):
          assert call("Tidy", "u", "0", helper="Activation") == 1
          # Number 5 was made without the helper, so nobody knows what ran before it, and the next lower number stays.
          assert generations() == {5: (True, False), 4: (False, False), 1: (False, True)}, generations()
          tries_are({1: "", 4: "+0-3", 5: "+3"})

      with subtest("And back, at once"):
          go_to(1, "now")
          assert running() == good
          machine.fail("test -e /etc/newer")
    '';
}
