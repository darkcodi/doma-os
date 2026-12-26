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

    # The last picture stays until the greeter draws its first one.
    systemd.services.plymouth-quit.serviceConfig.ExecStart = [
      ""
      "-${plymouth} quit --retain-splash"
    ];
  };
}
