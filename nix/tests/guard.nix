# Programs that want to be root, and an owner who has to click (`crates/machines/src/tests/guard.rs`): with the real `sudo`, polkit,
# kernel and desktop. The other tests have it turned off, because they do things that need root without anybody in front of the
# computer (`nix/vm-tests.nix`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-guard";
  test = "guard";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.guard.asksForRoot = lib.mkForce true;
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      environment.systemPackages = [
        # Stands in for Claude Code: runs what is written into a file of its own, and says how it went.
        (pkgs.writeShellScriptBin "agent" ''
          mkfifo ~/agent-in
          while read -r line < ~/agent-in; do
            rm -f ~/agent-code
            bash -c "$line" > ~/agent-out 2>&1
            echo $? > ~/agent-code
          done
        '')
        pkgs.expect
        pkgs.gcc
        pkgs.socat
        pkgs.tmux
        pkgs.util-linux
        pkgs.wtype
      ];
      # Something that nobody misses when it restarts.
      systemd.services.sample = {
        description = "Sample";
        wantedBy = [ "multi-user.target" ];
        serviceConfig.ExecStart = "${pkgs.coreutils}/bin/sleep infinity";
      };
    };
}
