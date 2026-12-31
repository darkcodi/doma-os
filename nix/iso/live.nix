# The live desktop. Everything it writes is in memory, and it leaves the disks of the computer alone
# (docs/INSTALLER.md, "Starting from the drive").
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) owner package setup;
  home = config.users.users.${owner}.home;
  # Names the two choices of the boot menu, which are made of these two words.
  choice = first: priority: {
    system.nixos.distroName = lib.mkOverride priority first;
    system.nixos.label = lib.mkForce "Doma";
  };
in
{
  config = lib.mkMerge [
    (choice "Try" 50)
    {
      specialisation.install.configuration = {
        imports = [ (choice "Install" 40) ];
        boot.kernelParams = [ "doma.install" ];
      };

      # The profile on an image doesn't say whose it is.
      doma.owner = lib.mkIf (!setup ? account) "visitor";
      doma.computer = "live";
      doma.apps.fixed = true;

      # Nobody knows the computer beforehand.
      hardware.enableAllHardware = true;
      hardware.enableRedistributableFirmware = lib.mkForce (!config.doma.image.lightweight);
      hardware.firmware = lib.mkIf config.doma.image.lightweight (
        lib.mkForce [
          (pkgs.callPackage ./firmware.nix { })
          pkgs.wireless-regdb
        ]
      );

      boot.loader.systemd-boot.enable = false;
      environment.persistence."/persistent/system".enable = false;
      # The installer reads repositories and passphrases into it.
      boot.runSize = "75%";

      # Nobody has to sign in, and Return opens the lock screen.
      users.users.${owner} = {
        hashedPasswordFile = lib.mkForce null;
        hashedPassword = "";
      };
      security.pam.services.doma-lock.allowNullPassword = true;
      services.greetd.settings.initial_session = {
        user = owner;
        command = "${package}/bin/doma-session-manager";
      };
      # Whoever sits here has all rights, and there is no password to ask for on a text console either.
      services.getty.autologinUser = owner;
      # That goes for programs, too. The installer needs root, systemd starts it, and nothing here is worth a question.
      doma.guard.asksForRoot = false;
      # The desktop shows drives. The store of the live system is none, although it is a file that is opened like one.
      services.udev.extraRules = ''
        SUBSYSTEM=="block", KERNEL=="loop*", ENV{UDISKS_IGNORE}="1"
        # Another Linux leaves the screen of a laptop off when it hands over. Nobody has chosen a brightness here yet, and
        # systemd would make it 5%, which looks broken. A rule writes the sign for percent twice.
        SUBSYSTEM=="backlight", ENV{ID_BACKLIGHT_CLAMP}="60%%"
      '';
      # Nobody has a password here that could open Doma Keys again. See `doma-keys-live` below.
      doma.keys.closesWithScreen = lib.mkForce false;

      # An account without a password stays inside.
      services.openssh.enable = lib.mkForce false;

      # **Install Doma** in the boot menu is the same desktop with the installer open.
      systemd.user.services.doma-install = {
        description = "Opens the installer";
        wantedBy = [ "doma-session.target" ];
        after = [ "doma-session.target" ];
        partOf = [ "doma-session.target" ];
        unitConfig.ConditionKernelCommandLine = "doma.install";
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
          ExecStart = "${config.systemd.package}/bin/busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass installer 0 \"\"";
          # The desktop may still be starting.
          Restart = "on-failure";
          RestartSec = 1;
        };
      };

      systemd.services = {
        # Apps would wait for somebody to sign in with a password. Everything is in memory, so any password does, and nobody has to know it.
        doma-keys-live = {
          description = "Opens Doma Keys";
          wantedBy = [ "multi-user.target" ];
          environment = {
            PAM_TYPE = "auth";
            PAM_USER = owner;
          };
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
          };
          script = "head -c 32 /dev/urandom | base64 | tr -d '\\n' | ${package}/bin/doma-keys-sign-in";
        };
        # The desktop on the drive goes into the empty home folder.
        doma-live-home = {
          description = "Brings the profile on the drive";
          wantedBy = [ "multi-user.target" ];
          before = [ "greetd.service" ];
          path = [ pkgs.git ];
          unitConfig = {
            RequiresMountsFor = [
              "/iso"
              home
            ];
            ConditionPathExists = "/iso/doma/desktop.doma";
          };
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            User = owner;
            ExecStart = "${package}/bin/doma-installer --live-home ${home}";
          };
        };
        # The installer's builds are all that this computer has to do.
        nix-daemon.serviceConfig.MemoryHigh = lib.mkForce "infinity";
      }
      # Nothing is kept, and there is no other version to go to.
      //
        lib.genAttrs
          [
            "doma-folders-boot"
            "doma-folder-helper"
            "doma-tidy"
            "doma-starts"
            "doma-starts-boot"
            "doma-activation-helper"
            "doma-keep-password"
            "doma-radio-keeper"
            "doma-keep-bluetooth"
          ]
          (_: {
            enable = false;
          });
      systemd.paths.doma-keep-password.enable = false;
      systemd.timers.doma-tidy.enable = false;
      environment.extraSetup = ''
        rm $out/share/dbus-1/system-services/os.doma.{Folders,Activation,Starts}.service
      '';
      system.switch.enable = false;

      # The store lies in memory above the drive. Clearing it would throw away the system that is about to be installed.
      nix.settings.min-free = lib.mkForce 0;

      # What the installer starts.
      environment.systemPackages = [
        config.doma.image.disko.program
        pkgs.btrfs-progs
        pkgs.cryptsetup
        pkgs.dosfstools
        pkgs.e2fsprogs
        pkgs.lvm2.bin
        pkgs.openssh
        pkgs.util-linux
      ];
      boot.supportedFilesystems = {
        btrfs = true;
        vfat = true;
      };
    }
  ];
}
