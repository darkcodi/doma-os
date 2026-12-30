# Apps that ask, on a computer that had an older Doma until a moment ago (`crates/machines/src/tests/rooms.rs`).
#
# `machine` starts with a Doma that knows no rooms, and with one app. The next version has this source, and more apps. `web`
# is the router at home, which gives out addresses and knows names, and behind it is a small internet: one address with a page.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  router = "192.168.1.2";
  internet = "203.0.113.1";

  now = import ./lib/seen.nix {
    inherit pkgs;
    doma = desktop;
  };
  # The last release that knew no rooms, 0.2.5, with the very programs that people have. This source without its rooms wouldn't do: it
  # refuses to open an app that needs one. This line stays as it is after a release.
  before = import ./lib/seen.nix {
    inherit pkgs;
    inherit
      (import ./lib/released.nix {
        release = builtins.getFlake "github:darkcodi/doma-os/798b4b3d360621c48cd1687d2fb26cb37f6c6338?narHash=sha256-BDPg%2Bvhasx1ybeOAi90RL1eK%2FNXKplmQHAfDBXdkBss%3D";
      })
      doma
      ;
  };
in
{
  name = "doma-rooms";
  test = "rooms";
  nodes.machine =
    { lib, ... }:
    let
      with-apps =
        apps: lib.recursiveUpdate (lib.importJSON ../checks/setup.json) { software = { inherit apps; }; };
    in
    {
      imports = [
        vm
        ./lib
      ];
      doma = {
        package = lib.mkForce before;
        apps.overlays = [ ./lib/asking-apps.nix ];
        setup = lib.mkForce (with-apps [
          "hello"
          "veteran"
        ]);
      };
      system.switch.enable = true;
      specialisation.next.configuration.doma = {
        package = lib.mkOverride 40 now;
        setup = lib.mkOverride 40 (with-apps [
          "galculator"
          "hello"
          "oldtimer"
          "probe"
          "veteran"
        ]);
      };
      # NetworkManager finds its only cable and gets everything from the router.
      networking = {
        interfaces = lib.mkForce { };
        extraHosts = lib.mkForce "";
      };
      virtualisation.qemu.networkingOptions = lib.mkForce [ "-nic none" ];
      virtualisation.memorySize = lib.mkForce 3072;
    };
  nodes.web =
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
      services.dnsmasq = {
        enable = true;
        resolveLocalQueries = false;
        settings = {
          interface = "eth1";
          bind-interfaces = true;
          no-resolv = true;
          no-hosts = true;
          dhcp-range = "192.168.1.100,192.168.1.200";
          dhcp-option = [
            "option:router,${router}"
            "option:dns-server,${router}"
          ];
          address = [
            "/pictures.example/${internet}"
            "/tracker.example/${internet}"
          ];
        };
      };
      # Says which of its addresses was called.
      systemd.sockets.page = {
        wantedBy = [ "sockets.target" ];
        socketConfig = {
          ListenStream = "0.0.0.0:80";
          Accept = true;
        };
      };
      systemd.services."page@" = {
        serviceConfig.StandardInput = "socket";
        path = [ pkgs.coreutils ];
        script = ''
          while IFS= read -r line && [ "$line" != $'\r' ]; do
            case $line in Host:*) host=''${line%$'\r'} ;; esac
          done
          printf 'HTTP/1.0 200 OK\r\n\r\nthe page of %s\n' "''${host#Host: }"
        '';
      };
    };
  facts =
    { nodes }:
    {
      inherit router now;
      set = nodes.machine.specialisation.next.configuration.doma.apps.set;
    };
}
