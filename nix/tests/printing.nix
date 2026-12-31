# The real CUPS with two printers (`crates/machines/src/tests/printing.rs`).
#
# One needs no driver: `ippeveprinter` comes with CUPS and answers as a printer with IPP Everywhere does. It is on the same computer and
# has the same sort of name, as one on USB with `ipp-usb`. The other one is a port that writes down what it gets.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-printing";
  test = "printing";
  nodes.machine =
    { config, lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.setup = lib.mkForce (
        lib.recursiveUpdate (lib.importJSON ../checks/setup.json) {
          services.printing = true;
          printing.drivers = [ "brlaser" ];
        }
      );
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      systemd.services.harbor-printer = {
        description = "A printer that nobody has";
        wantedBy = [ "multi-user.target" ];
        after = [ "avahi-daemon.service" ];
        requires = [ "avahi-daemon.service" ];
        environment.HOME = "/var/lib/pages";
        serviceConfig = {
          StateDirectory = "pages";
          Restart = "on-failure";
          ExecStart = "${lib.getBin pkgs.cups}/bin/ippeveprinter -p 8631 -2 -k -d /var/lib/pages -M Doma -m Virtual -s 10,5 \"Harbor Printer (USB)\"";
        };
      };
      systemd.services.brother = {
        wantedBy = [ "multi-user.target" ];
        serviceConfig = {
          StateDirectory = "brother";
          ExecStart = "${pkgs.socat}/bin/socat -u TCP-LISTEN:9100,fork,reuseaddr OPEN:/var/lib/brother/page,creat,append";
        };
      };
      environment.systemPackages = [ config.services.printing.package ];
    };
}
