# Two computers with Tailscale, and a server for it that isn't Tailscale's own (`crates/machines/src/tests/tailscale.rs`).
#
# `harbor` is Headscale. It is also the router of the network and gives out the addresses, as at home, and behind it is a small
# internet: one address that says who is calling. `desktop` lets others connect, and `thinkpad` doesn't. Nothing here reaches
# Tailscale itself.
{
  pkgs,
  lib,
  vm,
  desktop,
  ...
}:
let
  router = "192.168.1.2";
  internet = "203.0.113.1";
  # By its place in the alphabet, which the driver of NixOS counts by.
  mac = number: "52:54:00:12:01:0${toString number}";

  # A profile with Tailscale. `services` has other switches, or changes one of these.
  setup =
    services: network:
    lib.recursiveUpdate (lib.importJSON ../checks/setup.json) {
      services = {
        tailscale = true;
      }
      // services;
      inherit network;
    };

  computer =
    name: services: network:
    { config, lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma = {
        computer = lib.mkForce name;
        setup = lib.mkForce (setup services network);
        package = lib.mkForce (
          import ./lib/seen.nix {
            inherit pkgs;
            doma = desktop;
          }
        );
      };
      # NetworkManager finds its only cable and gets everything from the router. The names of the others come from Tailscale, and
      # from nowhere else.
      networking = {
        interfaces = lib.mkForce { };
        extraHosts = lib.mkForce "";
      };
      virtualisation.qemu.networkingOptions = lib.mkForce [ "-nic none" ];
      # The relay of Headscale speaks HTTP here, and nobody signs a certificate for it.
      systemd.services.tailscaled = lib.mkIf config.services.tailscale.enable {
        environment.TS_DEBUG_USE_DERP_HTTP = "1";
      };
      # Doma has no SSH server. This is one from the owner's own Nix code.
      services.openssh.enable = true;
      # Somebody else with an account on this computer.
      users.users.bruno.isNormalUser = true;
      environment.systemPackages = [ pkgs.netcat ];
    };
in
{
  name = "doma-tailscale";
  test = "tailscale";
  nodes = {
    desktop = computer "desktop" { } { };
    thinkpad =
      let
        network.dns = [ router ];
        # What a build is after somebody has changed a switch in Control Panel.
        changed = services: {
          configuration.doma.setup = lib.mkOverride 40 (setup services network);
        };
      in
      {
        imports = [ (computer "thinkpad" { tailscale-incoming = false; } network) ];
        specialisation = {
          open = changed { };
          off = changed { tailscale = false; };
        };
      };
    harbor =
      { pkgs, ... }:
      {
        networking = {
          firewall.enable = false;
          interfaces.lo.ipv4.addresses = [
            {
              address = internet;
              prefixLength = 32;
            }
          ];
        };
        boot.kernel.sysctl."net.ipv4.ip_forward" = 1;
        services.dnsmasq = {
          enable = true;
          resolveLocalQueries = false;
          settings = {
            interface = "eth1";
            bind-interfaces = true;
            no-resolv = true;
            no-hosts = true;
            dhcp-range = "192.168.1.100,192.168.1.200";
            dhcp-host = [
              "${mac 1},192.168.1.11"
              "${mac 3},192.168.1.13"
            ];
            dhcp-option = [
              "option:router,${router}"
              "option:dns-server,${router}"
            ];
            address = "/printer.example/192.168.1.77";
          };
        };
        services.headscale = {
          enable = true;
          address = "0.0.0.0";
          settings = {
            server_url = "http://${router}:8080";
            derp = {
              urls = [ ];
              auto_update_enabled = false;
              server = {
                enabled = true;
                region_id = 999;
                region_code = "test";
                region_name = "Test";
                stun_listen_addr = "0.0.0.0:3478";
                ipv4 = router;
              };
            };
            dns = {
              base_domain = "olive.example";
              override_local_dns = false;
            };
          };
        };
        # Says from which address somebody calls.
        systemd.sockets.who = {
          wantedBy = [ "sockets.target" ];
          socketConfig = {
            # The address may come later.
            FreeBind = true;
            ListenStream = "${internet}:80";
            Accept = true;
          };
        };
        systemd.services."who@" = {
          serviceConfig.StandardOutput = "socket";
          script = "echo $REMOTE_ADDR";
        };
        environment.systemPackages = [ pkgs.netcat ];
      };
  };
  facts = { inherit router internet; };
}
