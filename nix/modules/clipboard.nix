# In a virtual machine, such as a preview: one clipboard with the desktop around it. QEMU offers a port for that, and on any
# other computer none of this does anything.
{ config, ... }:
let
  inherit (config.doma) owner package;
  port = "com.redhat.spice.0";
in
{
  services.udev.extraRules = ''
    SUBSYSTEM=="virtio-ports", ATTR{name}=="${port}", OWNER="${owner}", MODE="0600"
  '';
  systemd.user.services.doma-clipboard = {
    description = "The clipboard of the desktop around this one";
    wantedBy = [ "doma-session.target" ];
    partOf = [ "doma-session.target" ];
    after = [ "doma-session.target" ];
    unitConfig.ConditionPathExists = "/dev/virtio-ports/${port}";
    serviceConfig = {
      ExecStart = "${package}/bin/doma-portal clipboard";
      Slice = "session.slice";
      # The desktop was replaced.
      Restart = "on-failure";
      RestartSec = 1;
    };
  };
}
