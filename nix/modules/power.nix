# The battery, the lid, and how fast the computer is. What the owner has chosen is up to the session, see
# `services/session-manager/src/power.rs`. This is what it asks, and what counts where no session is: at the sign-in, on a text
# console, and if the session has crashed.
{ lib, pkgs, ... }:
let
  # Its command `powerprofilesctl` is written in Python and would bring all of that along. Doma asks the service itself. So
  # this is a copy of the finished program without the command, and nobody has to compile it. The names of both folders are
  # equally long, so the copy can name itself inside of a program, too.
  original = pkgs.power-profiles-daemon;
  withoutCommand = pkgs.runCommand original.name { disallowedReferences = [ original ]; } ''
    cp -r ${original} $out
    chmod -R u+w $out
    rm -r $out/bin
    grep -rlF ${original} $out | LC_ALL=C xargs -r sed -i "s|${original}|$out|g"
  '';
in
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

  # The power modes: Power saver, Balanced and Performance. It only does something when it is asked. Others with the same job can't run beside it.
  services.power-profiles-daemon = {
    enable = lib.mkDefault true;
    package = lib.mkDefault withoutCommand;
  };
}
