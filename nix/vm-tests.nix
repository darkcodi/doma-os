# Tests of whole Doma systems in virtual machines, by their names.
#
# Every file in `nix/tests` is one, and so are two in `nix/checks`. A test is a function that returns what `nix/tests/lib/run.nix`
# takes: its machines, and the name of the test in Rust. With a `testScript` instead, it is a module of the NixOS test driver.
# Among other things it gets `vm`, the module of a machine with Doma and an empty disk.
{
  inputs,
  pkgs,
  # Doma's modules, a module with the settings of the computer, and Doma's programs: those of the system alone, and all.
  module,
  computer,
  package,
  desktop,
  # The program with the tests in Rust.
  tests,
}:
let
  inherit (pkgs) lib;

  vm = {
    imports = [
      module
      computer
      ./vm.nix
    ];
    # For `nix/tests/lib/default.nix`.
    _module.args = { inherit (package) inside; };
    doma = {
      inherit package;
      # Only needed to work out another version.
      sources = lib.mkForce [ ];
    };
  };

  run =
    file:
    let
      test = import file {
        inherit
          inputs
          pkgs
          lib
          vm
          desktop
          ;
        doma = package;
      };
    in
    if test ? testScript then
      pkgs.testers.runNixOSTest {
        imports = [ test ];
        # Doma's modules say what may be installed.
        node.pkgsReadOnly = false;
      }
    else
      import ./tests/lib/run.nix { inherit pkgs tests; } test;

  files = lib.optionalAttrs (builtins.pathExists ./tests) (
    lib.filterAttrs (name: kind: kind == "regular" && lib.hasSuffix ".nix" name) (
      builtins.readDir ./tests
    )
  );
in
lib.mapAttrs' (
  name: _: lib.nameValuePair "vm-${lib.removeSuffix ".nix" name}" (run (./tests + "/${name}"))
) files
// {
  vm-system = run ./checks/system.nix;
  vm-session = run ./checks/session.nix;
}
