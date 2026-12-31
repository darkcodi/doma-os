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
    { config, lib, ... }:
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
        # As in `guard.nix`: the compositor believes only parts of the installed system, and has to find itself there.
        (lib.hiPrio (
          pkgs.runCommand "real-compositor" { } ''
            mkdir -p $out/bin
            ln -s ${desktop}/bin/doma-compositor $out/bin/
          ''
        ))
        pkgs.git
        pkgs.libsecret
        pkgs.openssh
        pkgs.wl-clipboard
      ];
      # Somewhere to push to, on the same computer.
      services.openssh = {
        enable = true;
        authorizedKeysFiles = lib.mkForce [ "/run/git-keys" ];
      };
      users.groups.git = { };
      users.users.git = {
        isSystemUser = true;
        group = "git";
        home = "/srv/git";
        createHome = true;
        shell = "${pkgs.git}/bin/git-shell";
      };
      # The same system with another service of Doma Keys, as after an update.
      specialisation.newer.configuration.systemd.services.doma-keys.environment.DOMA_NEWER = "1";
      # The same with the box in Security Settings empty.
      specialisation.off.configuration.doma.setup = lib.mkForce (
        lib.recursiveUpdate config.doma.setup { security.doma-keys = false; }
      );
    };
}
