# Two computers with one profile, and a third one (`crates/machines/src/tests/two_computers.rs`).
#
# `desktop` and `thinkpad` build and switch by themselves, like a real computer. `attic` comes third. It holds the bare
# repository as well, and is the Git host that the others reach with their own SSH keys.
{
  inputs,
  pkgs,
  lib,
  vm,
  desktop,
  ...
}:
let
  installed =
    computer:
    import ./lib/installed.nix {
      inherit
        inputs
        pkgs
        desktop
        computer
        ;
      apps = [
        "foot"
        "tree"
      ];
    };
in
{
  name = "doma-two-computers";
  nodes = {
    desktop = installed "desktop";
    thinkpad = installed "thinkpad";
    attic = {
      imports = [
        vm
        ./lib
      ];
      doma = {
        computer = lib.mkForce "attic";
        # What the installer finds out about a computer.
        recorded."hardware.json" = builtins.toFile "hardware.json" (
          builtins.toJSON {
            computer = "attic";
            hardware.platform = pkgs.stdenv.hostPlatform.system;
          }
        );
        package = lib.mkForce (
          import ./lib/seen.nix {
            inherit pkgs;
            doma = desktop;
          }
        );
      };
      environment.systemPackages = [ pkgs.git ];
      services.openssh = {
        enable = true;
        authorizedKeysFiles = lib.mkForce [ "/run/git-keys" ];
      };
      users.groups.git = { };
      users.users.git = {
        isSystemUser = true;
        group = "git";
        useDefaultShell = true;
      };
    };
  };
  test = "two-computers";
}
