# Protected files (`crates/machines/src/tests/protected.rs`): the owner's keys, tokens and folders with the real kernel, sign-in, Nix,
# OpenSSH, Cargo and desktop. How the kernel refuses, and what a crash of the guard does, is tried faster in `crates/protected` and
# `services/guard/tests/kernel.rs`, with `doma-small-vm files`. The windows with the real guard and a made-up kernel are in
# `tests/cases/protected-files`.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-protected";
  test = "protected";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      # Cargo and the linker beside the desktop.
      virtualisation.memorySize = 3072;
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
        # The same names, made by somebody else.
        (pkgs.runCommand "restic-0.18" { } ''
          mkdir -p $out/bin
          cp ${pkgs.pkgsStatic.busybox}/bin/busybox $out/bin/restic
        '')
        # Stands in for Claude Code, and has its name. It does what is written into a file, and says how it went.
        (pkgs.runCommand "claude" { } ''
          mkdir -p $out/bin
          cp ${pkgs.bash}/bin/bash $out/bin/claude
        '')
        pkgs.b3sum
        pkgs.cargo
        pkgs.gcc
        pkgs.gh
        pkgs.git
        pkgs.libsecret
        pkgs.openssh
        pkgs.rustc
        pkgs.strace
        pkgs.util-linux
      ];
      environment.etc.agent.text = ''
        mkfifo ~/agent-in
        while read -r line < ~/agent-in; do
          rm -f ~/agent-code
          bash -c "$line" > ~/agent-out 2>&1
          echo $? > ~/agent-code
        done
      '';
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
    };
}
