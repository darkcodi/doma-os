# What shows until the desktop is there: a dialog with three houses at night that asks for the passphrase of the disk
# (nix/splash). Plymouth shows it.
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
  };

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
        # The console shows for a moment between signing in and the desktop, and its cursor would be a dash on the blue ground.
        "vt.global_cursor_default=0"
      ];
      # Before Plymouth hears of a display, it is known how large the dialog has to be there.
      initrd.services.udev.rules = ''
        ACTION!="remove", SUBSYSTEM=="drm", KERNEL=="card[0-9]*", RUN+="${pkgs.bash}/bin/bash /etc/plymouth/doma-size"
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
      "vconsole.conf".source = lib.mkForce vconsole;
    };

    # The last picture stays until there is something else to see. So Plymouth lets go of the display before the greeter
    # starts, and only ends once somebody can sign in, or once a session has begun that nobody had to sign in to.
    services.greetd = {
      greeterManagesPlymouth = true;
      package = config.doma.build.greetd;
    };
    systemd = {
      services = {
        greetd.serviceConfig = {
          # Otherwise it waits until nothing else starts any more, for up to six seconds, and once more for the line below. That
          # is for programs whose text would mix with that of the system.
          Type = lib.mkForce "simple";
          ExecStartPre = [ "-${plymouth} deactivate" ];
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
