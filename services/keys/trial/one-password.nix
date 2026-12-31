# The same machine with the part between Doma Keys and 1Password, in its real unit, with the real guard and a real session: once with the real `op`,
# but without any way to the internet, and once with a made-up app of 1Password in the place of the real one. What happens is in `one-password.sh`.
#
#   services/keys/trial/try.sh PROGRAMS WORK 600 one-password.nix
#
# PROGRAMS/bin also needs doma-keys-1password, doma-keys-link and the example `try_op` of that crate (`--features fake`), doma-fake-1password,
# the example `window` of this one under the name doma-keys, and `stage` under the names doma-session-manager and doma-keys-desk. WORK/out needs
# the folder `op` that `try_op fetch` has made.
{ programs }:
import ./machine.nix {
  inherit programs;
  steps = ./one-password.sh;
  more = [
    ../../../nix/modules/doma-keys-1password.nix
    (
      { config, pkgs, ... }:
      let
        # As the package of nixpkgs is built: a starter, and the file that runs.
        app = pkgs.runCommand "1password-made-up" { } ''
          mkdir -p $out/bin $out/share/1password
          cp ${config.doma.package}/bin/doma-fake-1password $out/share/1password/1password
          printf '#!/bin/sh\nexec %s 1PASSWORD_SDK_INTERGATIONS\n' $out/share/1password/1password > $out/bin/1password
          chmod +x $out/bin/1password
        '';
      in
      {
        virtualisation.restrictNetwork = true;
        environment.systemPackages = [ app ];
        environment.etc."trial/session".source = "${config.doma.package}/bin/doma-session-manager";
      }
    )
  ];
}
