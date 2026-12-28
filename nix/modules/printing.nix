# Printing, only where the owner has turned it on. Printers says what it finds (`apps/printers`), over the socket of CUPS.
{ config, lib, ... }:
{
  # Not `services.printing.enable`: ipp-usb would like to decide that, and then each would wait for the other.
  config = lib.mkIf (config.doma.setup.services.printing or false) {
    services = {
      printing = {
        # Starts with the first question, and ends when nothing prints and nobody asks.
        enable = true;
        # It would look for the printers of others all the time. Printers and apps find them without it.
        browsed.enable = false;
        extraConf = ''
          # A document waits until there is paper, also over a weekend. Usually it would be gone after three hours.
          MaxJobTime 0
          # The queue is kept across restarts. What is printed doesn't stay with it, and its title only for a day.
          PreserveJobFiles No
          PreserveJobHistory 86400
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
    # ipp-usb brings scanning along. The owner's own Nix code can turn it on.
    hardware.sane.enable = lib.mkOverride 900 false;
  };
}
