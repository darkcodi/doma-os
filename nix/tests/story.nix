# The example of README.md on real computers (`crates/machines/src/tests/story.rs`).
#
# `home` is what else there is in the house: the router that gives out addresses, and a Git host with a bare repository.
#
# The app is a terminal, because Blender needs 4.8 GB. Its own files are on both disks already, in place of a package cache.
# The systems around it are built during the test.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  installed =
    computer: more:
    import ./lib/installed.nix (
      more
      // {
        inherit
          inputs
          pkgs
          desktop
          computer
          ;
        apps = [ "foot" ];
      }
    );
in
{
  name = "doma-story";
  nodes = {
    desktop = installed "desktop" { };
    laptop = installed "laptop" { takesThePlaceOf = "desktop"; };
    home =
      { config, lib, ... }:
      {
        virtualisation.memorySize = 512;
        networking.firewall.enable = false;
        services.dnsmasq = {
          enable = true;
          resolveLocalQueries = false;
          settings = {
            port = 0;
            interface = "eth1";
            dhcp-range = "192.168.1.100,192.168.1.200,12h";
          };
        };
        services.openssh = {
          enable = true;
          authorizedKeysFiles = lib.mkForce [ "/run/git-keys" ];
        };
        environment.systemPackages = [ pkgs.git ];
        users.groups.git = { };
        users.users.git = {
          isSystemUser = true;
          group = "git";
          home = "/srv/git";
          createHome = true;
          shell = "${pkgs.git}/bin/git-shell";
        };
      };
  };
  test = "story";
  facts = { nodes }: { "git host" = nodes.home.networking.primaryIPAddress; };
}
