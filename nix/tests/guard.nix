# Programs that want to be root, and an owner who has to click (`crates/machines/src/tests/guard.rs`): with the real `sudo`, polkit,
# kernel and desktop. The other tests have it turned off, because they do things that need root without anybody in front of the
# computer (`nix/vm-tests.nix`). `guard-attacks.nix` has programs that try to get around it, on the same computer.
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
        (import ./lib/real-desktop.nix { inherit desktop; })
        ./lib/agent.nix
      ];
      doma.guard.asksForRoot = lib.mkForce true;
      environment.systemPackages = [
        pkgs.socat
        pkgs.tmux
      ];
      # Something that nobody misses when it restarts.
      systemd.services.sample = {
        description = "Sample";
        wantedBy = [ "multi-user.target" ];
        serviceConfig.ExecStart = "${pkgs.coreutils}/bin/sleep infinity";
      };
    };
}
