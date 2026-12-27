# A computer whose firmware begins with Doma's menu, as after an installation, and an update of it that doesn't start: with
# Bluetooth, there is no greeter.
{ config, lib, ... }:
{
  boot.loader.efi.canTouchEfiVariables = lib.mkOverride 40 true;
  doma.bootMenu = {
    # What the test looks for on the display.
    scale = 100;
    # A busy computer may take its time until the key is there. The watchdog wouldn't wait longer.
    wait = 10000;
  };
  services.greetd.settings.default_session.command = lib.mkIf config.doma.setup.services.bluetooth (
    lib.mkOverride 40 "/run/current-system/sw/bin/false"
  );
  # Three starts of a minute and a half each prove nothing more than three short ones.
  systemd.services.doma-greeter-ready.serviceConfig.TimeoutStartSec =
    lib.mkIf config.doma.setup.services.bluetooth
      (lib.mkForce 15);
}
