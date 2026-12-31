# What a program has planted in the home folder is gone after a restart, before anything of the owner runs
# (`crates/machines/src/tests/starts.rs`).
{ pkgs, vm, ... }:
{
  name = "doma-starts";
  test = "starts";
  nodes.machine =
    { config, lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      # Somebody who sits in front of it, so that the services of the owner start.
      services.greetd.settings.initial_session = {
        user = config.doma.owner;
        command = "${pkgs.coreutils}/bin/sleep infinity";
      };
      # The look may take 20 seconds. More than a few would prove nothing more about one that hangs.
      systemd.services.doma-starts-boot.serviceConfig.TimeoutStartSec = lib.mkForce 4;
    };
}
