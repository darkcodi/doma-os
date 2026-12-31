# The same machine with the passwords of apps: a real session with a desk in it, and `before`, which is Doma as it was with oo7. What happens is in
# `apps.sh`: the update in the middle of a session, a visit in the older Doma, and more.
#
#   services/keys/trial/try.sh PROGRAMS WORK 600 apps.nix
#
# PROGRAMS/bin also needs the example `stage` of this crate, under the names doma-session-manager, doma-keys-desk, doma-mail, chromium and stranger.
{ programs }:
import ./machine.nix ({
  inherit programs;
  steps = ./apps.sh;
  more = [
    (
      {
        config,
        lib,
        pkgs,
        ...
      }:
      let
        inherit (config.doma) package;
        session =
          more:
          pkgs.writeShellScript "session" ''
            PATH=/run/current-system/sw/bin
            date +%s.%N > /tmp/session.new; mv /tmp/session.new /tmp/session
            ${more}
          '';
      in
      {
        imports = [ ../../../nix/modules/doma-keys-apps.nix ];
        environment.systemPackages = [ pkgs.libsecret ];
        # greetd starts it by this name, and the guard believes only that.
        environment.etc."trial/session".source = "${package}/bin/doma-session-manager";
        specialisation.before = {
          inheritParentConfig = true;
          configuration = {
            environment.etc."trial/session".source = lib.mkForce (session "exec sleep infinity");
            services.oo7.enable = true;
            security.wrappers.oo7-daemon.enable = false;
            systemd.services.doma-keys.enable = false;
            systemd.sockets =
              lib.genAttrs
                [
                  "doma-keys-sign-in"
                  "doma-keys-owner"
                  "doma-keys-ssh"
                  "doma-keys-firefox"
                ]
                (_: {
                  enable = false;
                });
            systemd.user.services.doma-keys-apps.enable = false;
            security.pam.services.login.rules.auth.doma-keys.enable = false;
            security.pam.services.passwd.rules.password.doma-keys.enable = false;
          };
        };
      }
    )
  ];
})
