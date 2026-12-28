# After a power cut, everything that Nix knows about is there, or Nix knows that it isn't.
#
# Nix notes a new path in its database before the files of it are on the disk. If the power fails in the next half minute, the
# database says that the path is there, and its files are empty or missing. Nix never looks again. So whatever needs the path
# fails from then on, or has a broken file in it, and trying again changes nothing.
#
# Nix can wait for each file (`fsync-store-paths`). That makes every download longer: 7,000 files took 14 seconds on a laptop.
# So this looks afterwards instead, only if the computer wasn't shut down, and only at what was new then. What is broken goes,
# and is made or downloaded again when somebody wants it. Nix waits for that. The greeter doesn't.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  mark = "/nix/var/nix/doma-in-use";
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
        TimeoutStartSec = 600;
        # Everything else at the end of a session has written its files by now.
        ExecStop = pkgs.writeShellScript "doma-store-is-whole" ''
          sync --file-system /nix/var/nix && rm --force ${mark}
        '';
      };
      script = ''
        look() {
          # Linux writes a file within about a minute. Whatever is older than that is on the disk.
          sqlite3 -cmd '.timeout 60000' /nix/var/nix/db/db.sqlite \
            'select path from ValidPaths where registrationTime > (select max(registrationTime) from ValidPaths) - 300' |
            { nix store verify --no-trust --stdin 2>&1 || true; } | { grep --invert-match '^checking ' || true; } |
            { grep --only-matching --extended-regexp '/nix/store/[0-9a-z]{32}-[0-9a-zA-Z+._?=-]+' || true; } | sort --unique
        }
        if [ -e ${mark} ]; then
          broken=()
          for path in $(look); do
            nix-store --verify-path "$path" || broken+=("$path")
          done
          if [ "''${#broken[@]}" != 0 ]; then
            # What leads to them is just as new, and of no use without them. A set of apps has a link that keeps it.
            gone=$(nix-store --query --referrers-closure "''${broken[@]}")
            for link in /nix/var/nix/profiles/per-user/*/doma/*; do
              if [ -L "$link" ] && grep --quiet --line-regexp --fixed-strings "$(readlink "$link")" <<< "$gone"; then
                rm "$link"
              fi
            done
            # shellcheck disable=SC2086
            nix-store --delete --ignore-liveness $gone || echo "Something still needs them, so they stay as they are."
          fi
        fi
        : > ${mark}
        sync ${mark} "$(dirname ${mark})"
      '';
    };
    systemd.services.nix-daemon.wants = [ "doma-whole-store.service" ];
  };
}
