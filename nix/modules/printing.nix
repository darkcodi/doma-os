# Printing, only where the owner has turned it on. Printers says what it finds (`apps/printers`), over the socket of CUPS.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  # Drivers for printers that need one, by their names in the profile (`printing.drivers`). The same ones are in
  # `crates/profile/src/schema.rs`. They are small and free, and bring no other language into the system.
  drivers = {
    inherit (pkgs)
      brlaser
      epson-escpr
      epson-escpr2
      splix
      ;
  };
  driver =
    name:
    drivers.${name}
      or (throw "printing.drivers: this build of Doma has no driver named ${builtins.toJSON name}.");
in
{
  # Not `services.printing.enable`: ipp-usb would like to decide that, and then each would wait for the other.
  config = lib.mkIf (config.doma.setup.services.printing or false) {
    services = {
      printing = {
        # Starts with the first question, and ends when nothing prints and nobody asks.
        enable = true;
        # The pages of CUPS on localhost:631. CUPS never ends by itself while it has them, and Printers does the same.
        webInterface = lib.mkDefault false;
        # It would look for the printers of others all the time. Printers and apps find them without it.
        browsed.enable = false;
        # A setup from an older build doesn't name any.
        drivers = map driver (config.doma.setup.printing.drivers or [ ]);
        extraConf = ''
          # A document waits until there is paper, also over a weekend. Usually it would be gone after three hours.
          MaxJobTime 0
          # The queue is kept across restarts. What is printed doesn't stay with it. Its title stays for a
          # minute, so that Doma can ask what became of it, and CUPS can't end before it is gone.
          PreserveJobFiles No
          PreserveJobHistory 60
        '';
      };
      # Finds printers in the network.
      avahi = {
        enable = true;
        nssmdns4 = true;
        openFirewall = true;
      };
      # A printer on USB that needs no driver answers like one in the network, but only to this computer. udev starts it with
      # the printer, and without one it isn't there.
      ipp-usb.enable = true;
      # Nobody needs it, and it would stay once the first printer is added.
      colord.enable = lib.mkOverride 900 false;
    };
    # Opens the pages that are off.
    environment.extraSetup = "rm -f $out/share/applications/cups.desktop";
    # ipp-usb brings scanning along. The owner's own Nix code can turn it on.
    hardware.sane.enable = lib.mkOverride 900 false;
  };
}
