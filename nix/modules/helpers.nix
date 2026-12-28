# Doma's programs that run as root, and what they and the session have to know about this system.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) package setup owner;
  json = (pkgs.formats.json { }).generate;
in
{
  # Whose computer this is. Both helpers obey nobody else.
  environment.etc."doma/system.json".source = json "system.json" {
    version = 1;
    inherit owner;
    uid = config.users.users.${owner}.uid;
    computer = config.doma.computer;
    platform = pkgs.stdenv.hostPlatform.system;
    inherit (setup) build;
  };

  # What this version was made from. The activation helper and the session read it as `/run/current-system/doma`.
  system.systemBuilderCommands = lib.mkIf (config.doma.recorded != { }) ''
    mkdir -p "$out/doma"
    ${lib.concatStrings (
      lib.mapAttrsToList (path: file: ''
        mkdir -p "$out/doma/"${lib.escapeShellArg (dirOf path)}
        ln -s ${file} "$out/doma/"${lib.escapeShellArg path}
      '') config.doma.recorded
    )}
  '';

  # Programs of Doma, and those that they start by name.
  environment.systemPackages = [
    package
    pkgs.git
  ]
  # What connects the machine of a preview (crates/preview/src/programs.rs).
  ++ lib.optionals config.doma.previews [
    pkgs.bubblewrap
    pkgs.passt
    pkgs.virtiofsd
  ];

  # The machine itself takes several hundred megabytes. It comes over the network with the first preview, ready-made, and
  # until then the system only knows which one it is.
  doma.recorded = lib.mkIf config.doma.previews {
    qemu = builtins.toFile "qemu" (builtins.unsafeDiscardStringContext "${lib.getBin pkgs.qemu_kvm}");
  };

  # Finishes interrupted moves and shows the kept folders, before anyone can sign in and find them empty.
  systemd.services.doma-folders-boot = {
    description = "Shows the kept folders";
    wantedBy = [ "multi-user.target" ];
    before = [
      "greetd.service"
      "systemd-user-sessions.service"
    ];
    unitConfig.RequiresMountsFor = [
      "/persistent"
      "/home"
      "/run/doma/old-roots"
    ];
    # In the middle of a session, everything it does has been done.
    restartIfChanged = false;
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
      # Moving a large folder from one file system to another can take long, and stopping halfway helps nobody.
      TimeoutStartSec = "infinity";
      ExecStart = "${package}/bin/doma-folder-helper --boot";
    };
  };

  # No option here may give it mounts of its own, such as `ProtectSystem=` or `PrivateTmp=`: nobody else would see the
  # folders it mounts. The program refuses to start then.
  systemd.services.doma-folder-helper = {
    description = "Keeps folders after a restart";
    # A switch would interrupt a move. The next request starts the new one.
    restartIfChanged = false;
    serviceConfig = {
      Type = "dbus";
      BusName = "os.doma.Folders";
      ExecStart = "${package}/bin/doma-folder-helper";
      # For a move, reading and writing is all there is to do, and the desktop goes first.
      Nice = 10;
      IOSchedulingClass = "idle";
    };
  };

  # Erases previous roots whose days are over. Every start does that too, but some computers run for months.
  systemd.services.doma-tidy = {
    description = "Erases what was cleared away long enough ago";
    unitConfig.RequiresMountsFor = [
      "/persistent"
      "/run/doma/old-roots"
    ];
    serviceConfig = {
      Type = "oneshot";
      ExecStart = "${package}/bin/doma-folder-helper --tidy";
      Nice = 19;
      IOSchedulingClass = "idle";
    };
  };
  systemd.timers.doma-tidy = {
    description = "Once a day";
    wantedBy = [ "timers.target" ];
    timerConfig = {
      OnCalendar = "daily";
      Persistent = true;
      # Not at the moment when somebody sits down.
      RandomizedDelaySec = "1h";
    };
  };

  systemd.services.doma-activation-helper = {
    description = "Switches to a system the owner approved";
    # The switch that this helper asks for must not stop it. It ends by itself soon after.
    restartIfChanged = false;
    serviceConfig = {
      Type = "dbus";
      BusName = "os.doma.Activation";
      ExecStart = "${package}/bin/doma-activation-helper";
      # An open folder in the owner's home is all it needs from there, and that arrives as a descriptor.
      ProtectHome = true;
      PrivateTmp = true;
      # For itself. Nix and the switch run in units of their own, with limits of their own.
      MemoryMax = "256M";
      StateDirectory = "doma/activation";
      StateDirectoryMode = "0700";
      UMask = "0022";
    };
  };

  # NixOS refuses to switch when one of these changes, and Doma then waits for the next restart
  # (docs/ARCHITECTURE.md, "Going back and forth"). Kernel and drivers are compared by the activation helper.
  system.switch.inhibitors = {
    systemd = config.systemd.package.version;
    graphics = config.hardware.graphics.package.version;
  };
}
