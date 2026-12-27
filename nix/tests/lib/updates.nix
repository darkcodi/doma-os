# A computer with two updates on its disk, `bad` and `newer`, and what a test of them needs to know about its versions.
# For tests about starting: what stands in for the greeter only says that it is there, or doesn't.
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
      };
    };
in
{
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

  # For `updates.rs`.
  facts = nodes: {
    good = nodes.machine.system.build.toplevel;
    bad = nodes.bad.system.build.toplevel;
    newer = nodes.newer.system.build.toplevel;
  };

  # The start of a test script in Python, after `boots.py`.
  script = nodes: ''
    good = "${nodes.machine.system.build.toplevel}"
    bad = "${nodes.bad.system.build.toplevel}"
    newer = "${nodes.newer.system.build.toplevel}"

    ${builtins.readFile ./updates.py}
  '';
}
