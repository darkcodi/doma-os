# The machine of `services/keys/trial` with an SSH server and Git in it, and the settings of `nix/modules/doma-keys-ssh.nix`. `try.sh` of this
# folder builds and starts it, and `steps.sh` is what happens in there.
{ programs }:
import ../machine.nix {
  inherit programs;
  steps = ./steps.sh;
  more =
    { pkgs, ... }:
    {
      imports = [ ../../../../nix/modules/doma-keys-ssh.nix ];
      programs.git.enable = true;
      # For a sign-in on a console.
      systemd.services.trial.path = [ pkgs.shadow ];
      services.openssh = {
        enable = true;
        # Many of them fail on purpose.
        extraConfig = "PerSourcePenalties no";
      };
    };
}
