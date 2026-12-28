# After a power cut, everything that Nix knows about is there, or Nix knows that it isn't.
#
# Nix notes a new path in its database before the files of it are on the disk. If the power fails in the next half minute, the
# database says that the path is there, and its files are empty or missing. Nix never looks again. So whatever needs the path
# fails from then on, or has a broken file in it, and trying again changes nothing.
#
# Nix can wait for each file (`fsync-store-paths`). That makes every download longer: 7,000 files took 14 seconds on a laptop.
# So this looks afterwards instead, only if the computer wasn't shut down, and only at what was new then. What is broken goes,
# and is made or downloaded again when somebody wants it. Only what the computer runs with or can start stays as it is.
#
# Nix waits for that, for a minute at most. The greeter doesn't, unless a Doma build has something in `doma.home`: Home Manager
# asks Nix for something before anybody can sign in.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  whole-store = pkgs.writeShellScript "doma-whole-store" (builtins.readFile ./store.sh);
in
{
  config = lib.mkIf (config.nix.enable && !config.doma.apps.fixed) {
    systemd.services.doma-whole-store = {
      description = "Looks for files that a power cut has taken from the Nix store";
      wantedBy = [ "multi-user.target" ];
      # Nix forgets what keeps a path if that is in a folder which isn't there yet.
      after = [ "doma-folders-boot.service" ];
      before = [ "nix-daemon.service" ];
      restartIfChanged = false;
      path = [
        config.nix.package
        pkgs.gnugrep
        pkgs.sqlite
      ];
      environment = {
        NIX_REMOTE = "local";
        NIX_CONFIG = "experimental-features = nix-command";
      };
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        # If the time is up, the mark stays where it is, also at the shutdown, and the next start goes on from there.
        TimeoutStartSec = 60;
        ExecStart = "${whole-store} look";
        # Everything else at the end of a session has written its files by now.
        ExecStop = "${whole-store} note";
      };
    };
    systemd.services.nix-daemon.wants = [ "doma-whole-store.service" ];
  };
}
