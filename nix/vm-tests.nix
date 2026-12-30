# Tests of whole Doma systems in virtual machines, by their names.
#
# Every file in `nix/tests` is one, and so are two in `nix/checks`. A test is a function that returns what `nix/tests/lib/run.nix`
# takes: its machines, and the name of the test in Rust. Among other things it gets `vm`, the module of a machine with Doma and
# an empty disk.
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
      # Tests change the system without anybody in front of it. `guard.nix` has a hand on the mouse.
      guard.asksForRoot = lib.mkDefault false;
      # Only needed to work out another version.
      sources = lib.mkForce [ ];
    };
  };

  run =
    file:
    import ./tests/lib/run.nix { inherit pkgs tests; } (
      import file {
        inherit
          inputs
          pkgs
          lib
          vm
          desktop
          ;
        doma = package;
      }
    );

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
