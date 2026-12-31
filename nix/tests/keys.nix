# Doma Keys with the real sign-in, `passwd`, lock screen, desktop and systemd (`crates/machines/src/tests/keys.rs`): it opens and closes with
# them, and whatever is wrong with it, somebody can still sign in.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-keys";
  test = "keys";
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
      environment.systemPackages = [
        pkgs.libsecret
        pkgs.wl-clipboard
      ];
      # The same system with another service of Doma Keys, as after an update.
      specialisation.newer.configuration.systemd.services.doma-keys.environment.DOMA_NEWER = "1";
    };
}
