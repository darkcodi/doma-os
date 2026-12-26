# What shows until the desktop is there: three houses at night, and the question for the passphrase of the disk
# (nix/splash). Plymouth shows it.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  splash = pkgs.callPackage ../splash { };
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
        font = "${../../crates/look/assets/fonts/IBMPlexSans-Regular.ttf}";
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
      ];
      initrd.systemd = {
        contents = {
          "/etc/plymouth/doma".source = words;
          "/etc/vconsole.conf".source = lib.mkForce vconsole;
        };
        # What the names of the layouts mean.
        storePaths = [ "${pkgs.xkeyboard_config}/share/X11/xkb" ];
        services.plymouth-start.environment.XKB_CONFIG_ROOT = "${pkgs.xkeyboard_config}/share/X11/xkb";
      };
    };
    environment.etc = {
      "plymouth/doma".source = words;
      "vconsole.conf".source = lib.mkForce vconsole;
    };

    # The last picture stays until there is something else to see. So Plymouth lets go of the display before the greeter
    # starts, and only ends once somebody can sign in, or once a session has begun that nobody had to sign in to.
    services.greetd = {
      greeterManagesPlymouth = true;
      # greetd puts the display into text mode, for greeters that are made of text. That shows a black console, until
      # Doma's greeter has drawn itself a second or two later.
      package = pkgs.greetd.overrideAttrs (old: {
        postPatch = (old.postPatch or "") + ''
          substituteInPlace greetd/src/server.rs greetd/src/session/worker.rs \
            --replace-fail "KdMode::Text" "KdMode::Graphics"
        '';
      });
    };
    systemd = {
      services = {
        greetd.serviceConfig.ExecStartPre = [ "-${plymouth} deactivate" ];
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
