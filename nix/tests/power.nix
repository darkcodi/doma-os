# The battery, the lid and the speed on a whole computer (`crates/machines/src/tests/power.rs`). The battery is one of the
# kernel's own for tests, and the lid is a made-up device.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  # A device with one switch, SW_LID.
  lid = pkgs.writeText "lid" ''
    N: Made-up lid
    I: 0019 0000 0005 0000
    P: 00 00 00 00 00 00 00 00
    B: 00 21 00 00 00 00 00 00 00
    B: 05 01 00 00 00 00 00 00 00
  '';
in
{
  name = "doma-power";
  test = "power";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      boot.kernelModules = [
        "test_power"
        "uinput"
      ];
      # In place of the minute that people have.
      environment.sessionVariables.DOMA_LOW_BATTERY_SECONDS = "20";
      systemd.services.lid = {
        wantedBy = [ "multi-user.target" ];
        after = [ "systemd-modules-load.service" ];
        serviceConfig.ExecStart = "${pkgs.evemu}/bin/evemu-device ${lid}";
      };
      environment.systemPackages = [ pkgs.evemu ];
    };
}
