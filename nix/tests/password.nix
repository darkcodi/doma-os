# Another password in Users and Passwords, with a power cut before the disk has it, and with everything afterwards that asks for
# one (`crates/machines/src/tests/password.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-password";
  test = "password";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      environment.systemPackages = [ pkgs.libsecret ];
    };
}
