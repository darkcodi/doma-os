# Another password, with a power cut before the disk has it (`crates/machines/src/tests/password.rs`).
{ pkgs, vm, ... }:
{
  name = "doma-password";
  test = "password";
  nodes.machine = {
    imports = [
      vm
      ./lib
      ./lib/console.nix
    ];
    environment.systemPackages = [ pkgs.libsecret ];
  };
}
