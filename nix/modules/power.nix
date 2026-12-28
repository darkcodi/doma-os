# The battery, the lid, and how fast the computer is. What the owner has chosen is up to the session, see
# `services/session-manager/src/power.rs`. This is what it asks, and what counts where no session is: at the sign-in, on a text
# console, and if the session has crashed.
{ lib, ... }:
{
  services.upower = {
    enable = true;
    # Whatever the owner has chosen, and also if nobody answers: at 2% it turns off in an orderly way. There is no hibernation.
    percentageAction = 2;
    criticalPowerAction = "PowerOff";
  };

  # A session holds these back while the owner wants something else than sleep.
  services.logind.settings.Login = {
    HandleLidSwitch = "suspend";
    # Another display is plugged in.
    HandleLidSwitchDocked = "ignore";
    HandleSuspendKey = "suspend";
  };

  # As needed, or slower to save power. It only does something when it is asked. Others with the same job can't run beside it.
  services.power-profiles-daemon.enable = lib.mkDefault true;
}
