# Another desktop, next to your own (docs/ARCHITECTURE.md, "Trying another desktop"). `crates/preview` starts the machine
# and says at the top of `lib.rs` what it expects from the system inside.
{
  config,
  lib,
  modulesPath,
  pkgs,
  ...
}:
let
  inherit (config.doma) owner setup;
in
{
  imports = [ (modulesPath + "/profiles/qemu-guest.nix") ];

  # A shared desktop doesn't say whose it is.
  doma.owner = lib.mkIf (!setup ? account) "visitor";
  doma.computer = "preview";
  # A preview in a preview would have half the memory of half the memory.
  doma.previews = false;
  # Nothing can be made in here, so what the profile has is all there is.
  doma.apps.fixed = true;

  # The kernel is started directly. All that lasts is the home folder, and only until the owner has seen what is new in it.
  boot.loader.systemd-boot.enable = false;
  boot.loader.grub.enable = false;
  # It has no locked disk, and its window has something of its own to show until the desktop is there.
  boot.plymouth.enable = false;
  boot.initrd.availableKernelModules = [ "virtiofs" ];
  fileSystems = {
    "/" = {
      fsType = "tmpfs";
      options = [ "mode=755" ];
    };
    "/nix/store" = {
      device = "doma-store";
      fsType = "virtiofs";
      options = [ "ro" ];
      neededForBoot = true;
    };
    "/home/${owner}" = {
      device = "doma-home";
      fsType = "virtiofs";
    };
  };
  environment.persistence."/persistent/system".enable = false;

  # Nobody has to sign in, and Return opens the lock screen.
  users.users.${owner} = {
    hashedPasswordFile = lib.mkForce null;
    hashedPassword = "";
  };
  security.pam.services.doma-lock.allowNullPassword = true;
  services.greetd.settings.initial_session = {
    user = owner;
    # The window outside presses the power button when it closes, and nobody would see a question then.
    command = "${config.doma.package}/bin/doma-session-manager --power-button-ends";
  };

  # Everything in the home folder is on the disk outside, where the owner finds it when the preview closes. The folder helper
  # would put it into memory, starting with an empty folder in place of the profile. The other helper has nothing to switch
  # to. Doma's programs go on without the two, as long as the bus doesn't offer to start them.
  systemd.services =
    lib.genAttrs
      [
        "doma-folders-boot"
        "doma-folder-helper"
        "doma-tidy"
        "doma-activation-helper"
        # There are no radios.
        "doma-radio-keeper"
        "doma-keep-bluetooth"
      ]
      (_: {
        enable = false;
      });
  systemd.timers.doma-tidy.enable = false;
  environment.extraSetup = ''
    rm $out/share/dbus-1/system-services/os.doma.{Folders,Activation}.service
  '';
  # A portal's package is offered to the bus as a whole, so this has only the portal's part of it.
  xdg.portal.extraPortals = lib.mkForce [
    (pkgs.runCommand "doma-portal" { } ''
      mkdir -p $out/share/dbus-1
      ln -s ${config.doma.package}/share/xdg-desktop-portal $out/share/
      ln -s ${config.doma.package}/share/dbus-1/services $out/share/dbus-1/
    '')
  ];

  # The store is read-only, so nothing can be built or switched to in here.
  nix.enable = false;
  system.switch.enable = false;
  doma.sources = lib.mkForce [ ];
}
