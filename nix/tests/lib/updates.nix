# Computers for tests about starting, and versions that are on their disks already. What stands in for the greeter only says
# that it is there, or doesn't.
{
  inputs,
  pkgs,
  doma,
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
        ../../example.nix
        ../../image.nix
        ./.
        ./whole-disk.nix
      ];
      _module.args = { inherit (doma) inside; };
      doma = {
        package = doma;
        # Only needed to work out another version.
        sources = lib.mkForce [ ];
        # The test switches as a program of the owner's, and nobody sits there who could click (`nix/vm-tests.nix`).
        guard.asksForRoot = false;
      };
    };
  # Only a version for the disk of a computer, so nobody has to make a disk for it.
  version =
    { lib, ... }:
    {
      virtualisation.qemu.drives = lib.mkForce [ ];
    };
in
{
  # The computer that a test starts. `versions` are other machines of the test, and their systems are on its disk, as they are once
  # a build is done.
  with-versions =
    versions:
    { nodes, ... }:
    {
      imports = [
        computer
        good
      ];
      system.extraDependencies = map (name: nodes.${name}.system.build.toplevel) versions;
    };

  # A version that works, and says that it is another one.
  newer.imports = [
    computer
    good
    version
    { environment.etc."newer".text = "yes"; }
  ];

  # One whose greeter doesn't start.
  bad.imports = [
    computer
    bad
    version
    # A minute and a half would prove nothing more. The shell of the test is there before it is over.
    (
      { lib, ... }:
      {
        systemd.services.doma-greeter-ready.serviceConfig.TimeoutStartSec = lib.mkForce 8;
      }
    )
  ];
}
