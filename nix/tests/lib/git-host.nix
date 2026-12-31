# Somewhere to push to, on this computer. A test writes the keys that get in into `/run/git-keys`, and makes the repositories.
{ lib, pkgs, ... }:
{
  environment.systemPackages = [ pkgs.git ];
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
}
