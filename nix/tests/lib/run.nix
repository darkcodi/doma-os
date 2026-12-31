# Runs a test in virtual machines: `vm-<file>` in the checks. NixOS puts the machines together, as for its own tests. What
# happens on them is written in Rust, in `crates/machines/src/tests`.
#
# The result is a folder with the pictures of the test. If it fails, Nix leaves them where the result would have been, and the
# end of its log has the last lines of every console.
{
  pkgs,
  # The program with all of these tests.
  tests,
}:
{
  name,
  # The machines, by name. Each is a module for NixOS.
  nodes,
  # The name of the test in Rust.
  test,
  # What the test has to know from here, as texts by name: `fact("good")`. Or a function that gets the finished machines.
  facts ? { },
  # After this many seconds, it has failed. On a PC with nothing else to do, a test takes less than a minute (docs/TESTING.md). A
  # busy one can take ten times as long for a start.
  seconds ? 300,
}:
let
  inherit (pkgs) lib;
  machines =
    ((import (pkgs.path + "/nixos/lib") { inherit lib; }).evalTest {
      inherit name nodes;
      hostPkgs = pkgs;
      node = {
        inherit pkgs;
        # Doma's modules say what may be installed.
        pkgsReadOnly = false;
      };
    }).config;
  plan = pkgs.writeText "plan-of-${name}" (
    builtins.toJSON {
      machines = lib.mapAttrs (_: machine: machine.start_script) machines.driverConfiguration.vms;
      networks = machines.driverConfiguration.vlans;
      facts = lib.mapAttrs (_: toString) (
        if lib.isFunction facts then facts { inherit (machines) nodes; } else facts
      );
      inherit seconds;
    }
  );
in
pkgs.runCommand "vm-test-run-${name}"
  {
    requiredSystemFeatures = [
      "kvm"
      "nixos-test"
    ];
    # The networks between the machines.
    nativeBuildInputs = [ pkgs.vde2 ];
    passthru = { inherit (machines) nodes; };
  }
  ''
    ${tests}/bin/doma-vm-tests ${lib.escapeShellArg test} ${plan} $out
  ''
