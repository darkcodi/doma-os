# Three versions of a computer, a visit to the first one, and the way back (`crates/machines/src/tests/going_back.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-going-back";
  test = "going-back";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        apps = [
          "foot"
          "tailscale"
        ];
        # The installer writes every setting that leads to a system, also this one, which is on by itself.
        settings.services.tailscale-incoming = true;
        # What a system says that the installer has made. Without it, Doma can't know that a version leads to it, and builds another.
        more.doma.recorded = {
          "snapshot.json" = builtins.toFile "snapshot.json" (
            builtins.toJSON {
              id = "sha256-installation";
              format = 1;
              schema = 1;
              entry = "doma.toml";
              build = {
                from = "release";
                version = "1.0";
              };
              # The profile begins with the lock file of the system, which names the same versions in other words.
              files."flake.lock" = {
                sha256 = builtins.hashString "sha256" "that of the image";
                size = 0;
              };
            }
          );
          "passwords.json" = builtins.toFile "passwords.json" "{}";
        };
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes, and Tailscale waits for the network.
    virtualisation.vlans = [ ];
  };
}
