# Stands in for Claude Code: a shell that does what is written into a file, and says how it went. The owner starts it in Terminal with
# `agent -c '. /etc/agent'` (`crates/machines/src/agent.rs`), or as `claude`, which Doma knows by that name.
{ pkgs, ... }:
{
  environment.systemPackages = [
    (pkgs.runCommand "agent" { } ''
      mkdir -p $out/bin
      cp ${pkgs.bash}/bin/bash $out/bin/agent
      cp ${pkgs.bash}/bin/bash $out/bin/claude
    '')
  ];
  environment.etc.agent.text = ''
    mkfifo ~/agent-in
    while read -r line < ~/agent-in; do
      rm -f ~/agent-code
      bash -c "$line" > ~/agent-out 2>&1
      echo $? > ~/agent-code
    done
  '';
}
