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
  radio = "${btvirt}/bin/btvirt -l1";

  # A keyboard with three keys: Bluetooth (237), Wi-Fi (238) and all radios (247).
  keyboard = pkgs.writeText "keyboard" ''
    N: Keys for radios
    I: 0003 1209 0001 0001
    P: 00 00 00 00 00 00 00 00
    B: 00 03 00 00 00 00 00 00 00
    B: 01 00 00 00 00 00 00 00 00
    B: 01 00 00 00 00 00 00 00 00
    B: 01 00 00 00 00 00 00 00 00
    B: 01 00 00 00 00 00 60 80 00
  '';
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
      # As Doma was before it remembered radios.
      specialisation.before.configuration.disabledModules = [ ../modules/radios.nix ];

      boot.kernelModules = [
        "hci_vhci"
        "mac80211_hwsim"
        "uinput"
      ];
      boot.extraModprobeConfig = "options mac80211_hwsim radios=1";
      # The one inside is there as early as a real one. The other one is a stick that somebody plugs in.
      systemd.services.radio-inside = {
        wantedBy = [ "sysinit.target" ];
        after = [
          "systemd-modules-load.service"
          "systemd-udevd.service"
        ];
        unitConfig.DefaultDependencies = false;
        serviceConfig.ExecStart = radio;
      };
      systemd.services.radio-stick.serviceConfig.ExecStart = radio;
      systemd.services.keyboard = {
        wantedBy = [ "multi-user.target" ];
        after = [ "systemd-modules-load.service" ];
        serviceConfig.ExecStart = "${pkgs.evemu}/bin/evemu-device ${keyboard}";
      };
      environment.systemPackages = [ pkgs.evemu ];
      # Somebody who sits in front of it.
      services.greetd.settings.initial_session = {
        user = config.doma.owner;
        command = "${pkgs.coreutils}/bin/sleep infinity";
      };
    };
}
