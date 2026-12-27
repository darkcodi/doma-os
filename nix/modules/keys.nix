# Keys that mean something else than the kernel or systemd believe, and the power button.
{ config, ... }:
{
  # F12 of a ThinkPad from 2013 to 2016, such as the T460s, has a picture of six tiles and is for all apps. The kernel calls
  # it KEY_FILE, because it opened "Computer" in Windows 7. On other keyboards that key has a folder on it. The one for all
  # apps is KEY_ALL_APPLICATIONS, or KEY_DASHBOARD with its older name. `compositor/src/seat/shortcuts.rs` has it.
  services.udev.extraHwdb = ''
    evdev:name:ThinkPad Extra Buttons:dmi:bvn*:bvr*:bd*:svnLENOVO*:pn*:*
     KEYBOARD_KEY_1f=dashboard
  '';

  # A session asks what the computer should do and holds logind back meanwhile (`services/session-manager`). Whenever nobody
  # can ask, as on a text console, the button turns the computer off.
  services.logind.settings.Login.HandlePowerKey = "poweroff";
  # The kernel has two drivers for the button, and the first one that is loaded gets it. This one tells nobody that it was
  # pressed. It has systemd turn the computer off at once, and no app can save anything.
  boot.blacklistedKernelModules = [ "tiny_power_button" ];
  # That is just right while the passphrase of the disk is asked for, because logind isn't there yet. It goes before the
  # system starts, so that the other driver finds the button free.
  boot.initrd.availableKernelModules = [ "tiny_power_button" ];
  boot.initrd.systemd.services.doma-power-button =
    let
      modprobe = "${config.boot.initrd.systemd.package.kmod}/bin/modprobe";
    in
    {
      description = "Turns the computer off when its power button is pressed";
      wantedBy = [ "sysinit.target" ];
      before = [ "initrd-switch-root.target" ];
      conflicts = [ "initrd-switch-root.target" ];
      unitConfig.DefaultDependencies = false;
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        # Not every computer has such a button.
        ExecStart = "-${modprobe} tiny_power_button";
        ExecStop = "-${modprobe} -r tiny_power_button";
      };
    };
}
