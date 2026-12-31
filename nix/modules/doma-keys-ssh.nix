# The SSH agent of Doma Keys for the session and for services, and signing commits (docs/DOMA_KEYS.md, "Git, `gh` and SSH"). The service itself
# is in doma-keys.nix. `security.doma-keys = false` in the profile turns this off.
{ config, lib, ... }:
let
  agent = "/run/doma-keys/ssh";
  # Another agent that this system starts.
  hasOther = lib.any lib.id [
    config.programs.ssh.startAgent
    config.services.gnome.gcr-ssh-agent.enable
    (config.programs.gnupg.agent.enable && config.programs.gnupg.agent.enableSSHSupport)
  ];
in
{
  config = lib.mkIf (config.doma.setup.security.doma-keys or true) {
    # `ssh -A` to this computer brings an agent along, and the owner may have one of their own. Whoever was first stays.
    environment.extraInit = lib.mkIf (!hasOther) (
      # After everything that somebody else sets here.
      lib.mkAfter ''
        if [ -z "$SSH_AUTH_SOCK" ]; then
          export SSH_AUTH_SOCK="${agent}"
        fi
      ''
    );
    # systemd starts services of the owner without a shell. It reads this once, when they sign in.
    environment.etc."environment.d/60-doma-keys.conf" = lib.mkIf (!hasOther) {
      text = ''
        SSH_AUTH_SOCK=''${SSH_AUTH_SOCK:-${agent}}
      '';
    };

    # The service writes this file once the box of a key is on, and takes it away again (services/keys/src/ssh.rs). Without it, Git goes on as
    # usual. What the owner sets for themselves and in a project goes first. Another agent doesn't have the key, and no commit would work.
    programs.git.config = lib.mkIf (!hasOther) { include.path = "/run/doma-keys-git/config"; };
  };
}
