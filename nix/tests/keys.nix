# Doma Keys with the real sign-in, `passwd`, lock screen, desktop and systemd (`crates/machines/src/tests/keys.rs`): it opens and closes with
# them. `keys-trouble.nix` breaks it on the same computer.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-keys";
  test = "keys";
  nodes.machine = {
    imports = [
      vm
      (import ./lib/real-desktop.nix { inherit desktop; })
      ./lib/git-host.nix
    ];
    environment.systemPackages = [
      pkgs.libsecret
      pkgs.openssh
      pkgs.wl-clipboard
    ];
  };
}
