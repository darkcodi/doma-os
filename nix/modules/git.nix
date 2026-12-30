# The file with Git's settings for the whole computer, `/etc/gitconfig`. What the owner sets goes first, for themselves and in each
# project.
{ config, lib, ... }:
let
  inherit (config.doma) package;
  inherit (config.programs) git;
  check = "${package}/bin/doma-push-check";
in
{
  # Looks for keys in what a push sends away: `services/push-check`. A hook in the settings runs beside those that a project has, and
  # doesn't replace them. An older Git doesn't know this kind and leaves it out. `git config hook.doma-keys.enabled false` turns it
  # off for one project, and `security.keys-in-pushes` in the profile for all of them.
  programs.git.config.hook.doma-keys = {
    event = "pre-push";
    # A container can have this file and no programs of Doma. There, a push goes on as usual.
    command = "test ! -x ${check} || ${check}";
  };

  # NixOS writes the file only if it brings Git, too.
  environment.etc.gitconfig = lib.mkIf (!git.enable) {
    text = lib.concatMapStringsSep "\n" lib.generators.toGitINI git.config;
  };
}
