# Another password, with a power cut before the disk has it (`crates/machines/src/tests/password.rs`).
{ vm, ... }:
{
  name = "doma-password";
  test = "password";
  nodes.machine = {
    imports = [
      vm
      ./lib
      ./lib/console.nix
    ];
  };
}
