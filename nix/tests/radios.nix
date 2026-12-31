# Wi-Fi and Bluetooth stay off after a restart (`crates/machines/src/tests/radios.rs`), on a laptop with made-up radios. What
# only a ThinkPad has isn't there: a Bluetooth radio that is unplugged while it is off.
{ pkgs, vm, ... }:
let
  # BlueZ's emulator for radios, which is in its source and in no package.
  btvirt = pkgs.bluez.overrideAttrs (old: {
    pname = "btvirt";
    outputs = [ "out" ];
    configureFlags = old.configureFlags ++ [ "--enable-testing" ];
    buildFlags = [ "emulator/btvirt" ];
    doCheck = false;
    doInstallCheck = false;
    installPhase = "install -Dt $out/bin emulator/btvirt";
    postInstall = "";
    postFixup = "";
  });
in
{
  name = "doma-radios";
  test = "radios";
  nodes.machine =
    { config, lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.setup = lib.mkForce (
        lib.recursiveUpdate (lib.importJSON ../checks/setup.json) { services.bluetooth = true; }
      );

      boot.kernelModules = [
        "hci_vhci"
        "mac80211_hwsim"
      ];
      boot.extraModprobeConfig = "options mac80211_hwsim radios=1";
      # As early as a real one.
      systemd.services.radio-inside = {
        wantedBy = [ "sysinit.target" ];
        after = [
          "systemd-modules-load.service"
          "systemd-udevd.service"
        ];
        unitConfig.DefaultDependencies = false;
        serviceConfig.ExecStart = "${btvirt}/bin/btvirt -l1";
      };
      # Somebody who sits in front of it.
      services.greetd.settings.initial_session = {
        user = config.doma.owner;
        command = "${pkgs.coreutils}/bin/sleep infinity";
      };
    };
}
