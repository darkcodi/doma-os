# The machine of `services/keys/trial` with the real `gh` and Git in it, the units of `nix/modules/doma-keys-commands.nix`, and a made-up GitHub.
# `steps.sh` is what happens in there. PROGRAMS/bin also needs doma and doma-keys-github, built for tests:
#
#   services/keys/trial/try.sh PROGRAMS WORK 600 ../../keys-github/trial/machine.nix
{ programs }:
import ../../keys/trial/machine.nix {
  inherit programs;
  steps = ./steps.sh;
  more = [
    ({ pkgs, ... }: {
      imports = [ ../../../nix/modules/doma-keys-commands.nix ];
      environment.systemPackages = [ pkgs.gh ];
      programs.git.enable = true;
      # For a sign-in on a console.
      systemd.services.trial.path = [ pkgs.shadow ];
      # Only a build for tests goes by it.
      systemd.services.doma-keys-gh.environment.DOMA_GITHUB = "127.0.0.1:8080";
      systemd.services.github = {
        wantedBy = [ "multi-user.target" ];
        path = [ pkgs.socat ];
        script = "exec socat TCP-LISTEN:8080,bind=127.0.0.1,reuseaddr,fork EXEC:${pkgs.writeShellScript "github" ''
          said=
          while IFS= read -r line; do
            line=''${line%$'\r'}
            [ -n "$line" ] || break
            case $line in
              GET* | DELETE*) said=$line ;;
              authorization*) said="$said [$line]" ;;
            esac
          done
          echo "$said" >> /run/github
          printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\n\r\n{"login":"sam"}'
        ''}";
      };
    })
  ];
}
