# What the small machine of **Open in VM** is made of (docs/APP_ISOLATION.md, "In a VM"). It comes with the system, because hardly
# anything of it isn't there anyway: its own are the unpacked kernel, crosvm and the program that shows the windows, about 95 MB.
# Nothing of it runs as root, and nothing of it runs until somebody opens an app in it.
{ config, pkgs, ... }:
{
  # `doma-vm` finds it in `/run/current-system/doma/vm`.
  doma.recorded.vm = import ../vm-guest {
    inherit pkgs;
    fonts = config.fonts.packages;
    pointers = config.doma.build.dress;
  };
  # For its network, see `services/vm/src/cable.rs`.
  boot.kernelModules = [ "tun" ];
}
