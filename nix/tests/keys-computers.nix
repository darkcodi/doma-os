# Doma Keys on two computers (`crates/machines/src/tests/keys_computers.rs`). The entries go over a real `sshd`, sealed, and the 24 words open
# them on the other side.
#
# `home` is what else there is in the house: the router that gives out addresses, and a Git host with a bare repository.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  installed =
    computer:
    import ./lib/installed.nix {
      inherit
        inputs
        pkgs
        desktop
        computer
        ;
    };
in
{
  name = "doma-keys-computers";
  test = "keys-computers";
  nodes = {
    desktop = installed "desktop";
    laptop = installed "laptop";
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
  facts = { nodes }: { "git host" = nodes.home.networking.primaryIPAddress; };
}
