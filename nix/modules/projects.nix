# Projects of somebody else: what they would start without saying so waits for the owner's answer. `crates/project-starts` finds and blocks it,
# and `services/project` is the program that everything here starts.
#
# Nothing of this changes a file of the owner. Git and Claude Code read these places for the whole computer, and what the owner sets for
# themselves goes first.
{ config, lib, ... }:
let
  inherit (config.doma) package;
  isOn = config.doma.setup.security.new-projects or true;
  program = "${package}/bin/doma-project";
  # Its birth is the day on which Doma began to look. Whatever is older than that needs no answer.
  since = "/var/lib/doma/projects/since";
  # By this path, a session that goes on through an update still finds it.
  shell = "/run/current-system/sw/bin/doma-script-shell";
in
lib.mkIf isOn {
  # The programs do nothing without this file. So whoever turns it off is rid of it at once, also in a session that still has the
  # variables from below.
  environment.etc."doma/new-projects.json".text = builtins.toJSON { inherit since; };
  systemd.tmpfiles.rules = [
    "d /var/lib/doma 0755 root root -"
    "d /var/lib/doma/projects 0755 root root -"
    "f ${since} 0644 root root -"
  ];
  # Also on a computer that starts with an empty root. The day would be a new one each time.
  environment.persistence."/persistent/system".directories = [ "/var/lib/doma/projects" ];

  programs.git.config = {
    # A project can hide a whole repository in one of its folders, and the settings in there name programs. A prompt that asks Git how
    # things stand would start them. `git --git-dir` still opens such a repository, and so does everything that clones or pushes.
    safe.bareRepository = lib.mkDefault "explicit";
    # Right after Git has written files, and before the command behind it in the same line. It runs beside the project's own hooks.
    hook.doma-project = {
      event = [
        "post-checkout"
        "post-merge"
        "post-rewrite"
      ];
      # A container can have this file and no programs of Doma.
      command = "test ! -x ${program} || ${program} git";
    };
  };

  # Claude Code asks this program for settings before it reads anything of a project. The answer is empty, except in a project that
  # isn't allowed (`services/project/src/claude.rs`). A file of the owner in the same folder counts as before.
  environment.etc."claude-code/managed-settings.d/50-doma.json".text = builtins.toJSON {
    policyHelper = {
      path = "${package}/bin/doma-claude-policy";
      # Somebody may have to answer first. The program itself gives up earlier.
      timeoutMs = 900000;
    };
    # Editors and other programs that start Claude Code can go on restricting it.
    parentSettingsBehavior = "merge";
  };

  # npm and pnpm run the scripts of an install through it. For everything else it turns into the usual shell.
  environment.sessionVariables = {
    NPM_CONFIG_SCRIPT_SHELL = shell;
    PNPM_CONFIG_SCRIPT_SHELL = shell;
  };

  # A project that came as an archive is seen when somebody goes there, before the prompt asks Git about it.
  programs.bash.interactiveShellInit = lib.replaceStrings [ "@program@" ] [ program ] (
    builtins.readFile ./projects.bash
  );
  programs.zsh.interactiveShellInit = ''
    __doma_entered() { [[ ! -x ${program} ]] || ${program} entered "$PWD"; }
    chpwd_functions=(__doma_entered $chpwd_functions)
    __doma_entered
  '';
  programs.fish.interactiveShellInit = ''
    function __doma_entered --on-variable PWD
      test ! -x ${program}; or ${program} entered "$PWD"
    end
    __doma_entered
  '';
}
