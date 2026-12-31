# The passwords of apps in Doma Keys (services/keys/src/apps.rs), and what is left of oo7, which had them before (docs/DOMA_KEYS.md, "From oo7").
{
  config,
  lib,
  pkgs,
  ...
}:
{
  # **The unit of oo7 stays for good, and nothing starts it.** A switch stops the services of the owner that the new system doesn't have. In the
  # session in which Doma Keys arrives, that would be all passwords of apps. `services.oo7` would start it again at each sign-in. Its files are in
  # ~/.local/share/keyrings.
  systemd.packages = [ pkgs.oo7-server ];
  systemd.user.services.oo7-daemon = {
    restartIfChanged = false;
    unitConfig.ConditionUser = config.doma.owner;
    # Its files are protected (guard.nix), and in a room of its own the kernel can't tell which program it is. In a unit of a user, each of these
    # makes one. The others that it comes with stay.
    serviceConfig.PrivateUsers = lib.mkForce false;
    serviceConfig.ProtectSystem = lib.mkForce false;
    serviceConfig.PrivateTmp = lib.mkForce false;
    serviceConfig.PrivateDevices = lib.mkForce false;
    serviceConfig.PrivateNetwork = lib.mkForce false;
    serviceConfig.ProtectKernelTunables = lib.mkForce false;
    serviceConfig.ProtectKernelModules = lib.mkForce false;
    serviceConfig.ProtectControlGroups = lib.mkForce false;
    serviceConfig.ProtectClock = lib.mkForce false;
    # Without the wrapper of NixOS, which only locks memory. Doma swaps to memory.
    serviceConfig.ExecStart = [
      ""
      "${pkgs.oo7-server}/libexec/oo7-daemon"
    ];
  };
  # In that session, its files follow to a new password. Later on, this finds nobody and does nothing.
  security.pam.services.passwd.oo7.enable = true;

  # An app can be faster than the part of the desktop that brings Doma Keys to the message bus. Without this, it would hear that nobody keeps
  # passwords here, and make a key of its own. The bus lets it wait until the name is there, or this has ended.
  services.dbus.packages = [
    (pkgs.writeTextDir "share/dbus-1/services/org.freedesktop.secrets.service" ''
      [D-BUS Service]
      Name=org.freedesktop.secrets
      Exec=${pkgs.coreutils}/bin/false
      SystemdService=doma-keys-apps.service
    '')
  ];
  systemd.user.services.doma-keys-apps = {
    description = "Lets apps wait for Doma Keys";
    # The greeter has no passwords to keep.
    unitConfig.ConditionUser = config.doma.owner;
    serviceConfig = {
      ExecStart = "${pkgs.coreutils}/bin/sleep 30";
      Slice = "session.slice";
    };
  };
}
