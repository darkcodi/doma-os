# What shows until the desktop is there: a dialog with three houses at night that asks for the passphrase of the disk
# (nix/splash). Plymouth shows it.
#
# From there on, no display goes dark. Each program takes over the picture of the one before (compositor/src/backend/drm/stay.rs),
# and nothing here may come in between.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma.build) splash;
  inherit (config.services.xserver) xkb;
  first = list: lib.head (lib.splitString "," list);
  words = splash.words {
    inherit (config.doma) computer;
    layout = first xkb.layout;
    variant = first xkb.variant;
    rules = pkgs.xkeyboard_config;
    scale = config.doma.startScale;
    inherit main;
  };
  # A panel of a laptop often says nothing about itself, and then it has the name of its connector in the profile.
  shown = lib.filter (display: display.on or true) (config.doma.hardware.display or [ ]);
  is-built-in =
    display:
    lib.any (kind: lib.hasPrefix kind display.name) [
      "eDP-"
      "LVDS-"
      "DSI-"
    ];
  built-in = lib.filter is-built-in shown;
  main = lib.findFirst (display: display.main or false) null shown;
  first-seen =
    if main != null then
      [ main ]
    else if built-in != [ ] then
      built-in
    else
      shown;

  # Plymouth takes the keyboard from here, by names that NixOS leaves out. Without them it takes the American one, and the
  # passphrase of everybody else would be wrong.
  vconsole = pkgs.writeText "vconsole.conf" ''
    KEYMAP=${config.console.keyMap}
    ${lib.optionalString (config.console.font != null) "FONT=${config.console.font}"}
    XKBLAYOUT=${xkb.layout}
    XKBVARIANT=${xkb.variant}
    XKBOPTIONS=${xkb.options}
  '';

  plymouth = lib.getExe' config.boot.plymouth.package "plymouth";
in
{
  options.doma.startScale = lib.mkOption {
    type = lib.types.nullOr (lib.types.enum (lib.genList (step: 100 + 25 * step) 9));
    description = ''
      How large everything is before anybody has signed in, in hundredths. Without it, that suits the display. It is what the
      profile has for Main, then for the display that is built in, or for the only one.
    '';
    default =
      if lib.length first-seen == 1 then
        let
          wanted = (lib.head first-seen).scale or 1.0;
          steps = builtins.floor (wanted * 4 + 0.5);
        in
        25 * lib.max 4 (lib.min 12 steps)
      else
        null;
    defaultText = "that of the main display in the profile";
  };

  config = lib.mkIf config.boot.plymouth.enable {
    boot = {
      plymouth = {
        theme = "doma";
        themePackages = [ splash.theme ];
        font = "${../../crates/look/assets/fonts/tahoma.ttf}";
        # The theme has pictures for large displays. Plymouth would only stretch the small ones.
        extraConfig = "DeviceScale=1";
      };
      # The lines of the kernel and of systemd are in the journal, and `Esc` shows them.
      consoleLogLevel = lib.mkDefault 3;
      kernelParams = [
        "quiet"
        "udev.log_level=3"
        "systemd.show_status=auto"
        # Some firmware offers a serial console, and then Plymouth shows only text. Here is always somebody at a display.
        "plymouth.ignore-serial-consoles"
        "vt.global_cursor_default=0"
        # Consoles 1 to 6 show text, and `Ctrl+Alt+F2` and so on lead there. The greeter and the session are on number 7, which
        # shows none: when one of them ends, the kernel would put a console in place of its picture.
        "fbcon=vc:1-6"
      ];
      # Before Plymouth hears of a display, it is known how large the dialog has to be there. `RUN` would be too late if Plymouth
      # starts in the same moment, because it also asks which displays there are, and this one is in that list by then.
      initrd.services.udev.rules = ''
        ACTION!="remove", SUBSYSTEM=="drm", KERNEL=="card[0-9]*", PROGRAM=="${pkgs.bash}/bin/bash /etc/plymouth/doma-size"
      '';
      initrd.systemd = {
        contents = {
          "/etc/plymouth/doma".source = words;
          "/etc/plymouth/doma-size".source = ../splash/size.sh;
          "/etc/vconsole.conf".source = lib.mkForce vconsole;
        };
        storePaths = [
          "${pkgs.bash}/bin/bash"
          # What the names of the layouts mean.
          "${pkgs.xkeyboard_config}/share/X11/xkb"
        ];
        services.plymouth-start.environment.XKB_CONFIG_ROOT = "${pkgs.xkeyboard_config}/share/X11/xkb";
      };
    };
    # Whoever signs in on a text console gets the cursor back there. NixOS has a default of its own.
    services.getty.greetingLine = lib.mkOverride 900 "\\e[?25hDoma, \\l";
    environment.etc = {
      "plymouth/doma".source = words;
      # Plymouth remembers where its font was before the disk was open, and looks there again.
      "plymouth/fonts".source = config.boot.initrd.systemd.contents."/etc/plymouth/fonts".source;
      "vconsole.conf".source = lib.mkForce vconsole;
    };

    # The last picture stays until there is something else to see. So Plymouth lets go of the display before the greeter
    # starts, and only ends once somebody can sign in, or once a session has begun that nobody had to sign in to.
    services.greetd = {
      greeterManagesPlymouth = true;
      settings.terminal.vt = lib.mkForce 7;
    };
    # As long as anybody has a graphics card open, it goes on showing its last picture. In between two programs that is
    # systemd, which keeps it for a service without a process. Not a second card, which may want to sleep.
    services.udev.extraRules = ''
      SUBSYSTEM=="drm", KERNEL=="renderD[0-9]*", ATTRS{boot_vga}=="0", GOTO="doma_card_end"
      SUBSYSTEM=="drm", KERNEL=="renderD[0-9]*", TAG+="systemd", ENV{SYSTEMD_WANTS}+="doma-open-card@$kernel.service"
      LABEL="doma_card_end"
    '';
    systemd = {
      services = {
        "doma-open-card@" = {
          description = "Keeps the picture of the graphics card %I";
          # Also while the computer goes down.
          unitConfig.DefaultDependencies = false;
          bindsTo = [ "dev-dri-%i.device" ];
          after = [ "dev-dri-%i.device" ];
          restartIfChanged = false;
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = "${pkgs.bash}/bin/bash -c 'exec ${config.systemd.package}/bin/systemd-notify --fd=3 --fdname=card 3< /dev/dri/%I'";
            NotifyAccess = "all";
            FileDescriptorStoreMax = 1;
            # One of its own would end with everything else.
            Slice = "system.slice";
          };
        };
        # Below "Starting Doma" is a line about each step, from nix/splash/steps.toml. This program adds what isn't in there
        # if everything waits for it, such as a disk that somebody has unplugged.
        doma-start-words = {
          description = "Says what the start waits for";
          wantedBy = [ "sysinit.target" ];
          before = [ "shutdown.target" ];
          conflicts = [ "shutdown.target" ];
          restartIfChanged = false;
          unitConfig = {
            # From the first moment. The disks come later.
            DefaultDependencies = false;
            ConditionPathExists = "/run/plymouth/pid";
          };
          serviceConfig = {
            ExecStart = "${config.doma.package}/bin/doma-start-words ${../splash/steps.toml}";
            MemoryMax = "32M";
            CapabilityBoundingSet = "";
            NoNewPrivileges = true;
            RestrictAddressFamilies = "AF_UNIX";
          };
        };
        greetd = {
          # The first console has a sign-in in text, as the others do, also if there is no greeter. Those start when somebody goes
          # there, and for this one systemd never does that. Plymouth also leaves it in graphics mode, and nobody could get away
          # from there.
          wants = [ "getty@tty1.service" ];
          before = [ "getty@tty1.service" ];
          unitConfig = {
            After = lib.mkForce [ "systemd-user-sessions.service" ];
            Conflicts = lib.mkForce [ ];
          };
          serviceConfig = {
            # Otherwise it waits until nothing else starts any more, for up to six seconds, and once more for the line below.
            # That is for programs whose text would mix with that of the system.
            Type = lib.mkForce "simple";
            ExecStartPre = [
              # For the line that says that the sign-in starts. Plymouth draws twenty times in a second, and only as long as its
              # console is in front.
              "-${pkgs.coreutils}/bin/sleep 0.06"
              # As long as Plymouth has the display, it lets go of its console without a trace. After that, the kernel would
              # wait for ever until somebody puts that one into text mode, which shows.
              "-${pkgs.coreutils}/bin/timeout 3 ${pkgs.kbd}/bin/chvt 7"
              "-${plymouth} deactivate"
              # If the first console is in front all the same, nobody lets go of it any more, and the kernel doesn't even
              # answer whoever wants to leave it. greetd would wait for ever. That was seen once in 300 starts.
              "-${pkgs.bash}/bin/bash -c '[[ $(< /sys/class/tty/tty0/active) == tty7 ]] || exec ${config.systemd.package}/bin/systemctl start doma-leave-console.service'"
            ];
          };
        };
        # Only for that. In text mode, a console can be left, and systemd puts it there before the program starts. For a moment,
        # its text may show.
        doma-leave-console = {
          description = "Goes from the first console to that of the greeter";
          restartIfChanged = false;
          serviceConfig = {
            Type = "oneshot";
            TTYPath = "/dev/tty1";
            TTYReset = true;
            ExecStart = "${pkgs.kbd}/bin/chvt 7";
            TimeoutStartSec = 3;
          };
        };
        plymouth-quit = {
          wantedBy = lib.mkForce [ ];
          serviceConfig.ExecStart = [
            ""
            "-${plymouth} quit --retain-splash"
          ];
        };
        # Nothing has to wait for that.
        plymouth-quit-wait.wantedBy = lib.mkForce [ ];
      };
      paths.plymouth-quit = {
        description = "Waits until the desktop shows something";
        wantedBy = [ "multi-user.target" ];
        pathConfig = {
          PathExists = "/run/doma-greeter/ready";
          # Accounts of people have four digits. The greeter's own has three.
          PathExistsGlob = "/run/user/[1-9][0-9][0-9][0-9]*/doma/desktop.sock";
        };
      };
    };
  };
}
