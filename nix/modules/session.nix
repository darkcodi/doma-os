# Signing in, and what a session needs from the system around it.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) package;
  inherit (config.doma.build) dress;
  # A program of Doma that the message bus starts when somebody asks for it.
  onDemand = name: description: bus: {
    inherit description;
    partOf = [ "doma-session.target" ];
    after = [ "doma-session.target" ];
    # A switch in the middle of a session leaves its parts alone. The session manager replaces them.
    restartIfChanged = false;
    serviceConfig = {
      Type = "dbus";
      BusName = bus;
      ExecStart = "${package}/bin/${name}";
      Slice = "session.slice";
    };
  };
in
{
  # The login service is greetd. It checks the password with PAM and starts the session as its owner. What it shows
  # meanwhile is Doma's own greeter.
  services.greetd = {
    enable = true;
    # The greeter's user has no home folder, so what its compositor remembers goes to the folder below.
    settings.default_session.command = lib.mkDefault "${pkgs.coreutils}/bin/env DOMA_STATE=/run/doma-greeter/state ${package}/bin/doma-session-manager --greeter";
  };
  # While the greeter goes and the session comes, nobody draws, and the console shows for a moment. So its ground is the blue of
  # the desktop, and the others are colors that can be read on it.
  console.colors =
    let
      inherit (lib.importTOML ../../crates/look/assets/look.toml) color;
    in
    lib.mkDefault (
      [ (lib.removePrefix "#" color.desk) ]
      ++ lib.splitString " " "ffc0b8 c0f0b0 ffe0a0 c8dcff f4c8f4 b8f0f4 ffffff b8cce4 ffd8d0 d8ffc8 fff0c0 e0ecff ffe0ff d8ffff ffffff"
    );
  systemd.tmpfiles.settings.doma = {
    # Where the greeter says that it is there, see `boot.nix`.
    "/run/doma-greeter".d = {
      user = "greeter";
      group = "greeter";
      mode = "0755";
    };
    # What it shows: the owner's name, which the profile service puts here.
    "/persistent/doma/greeter".d = {
      user = config.doma.owner;
      group = "users";
      mode = "0755";
    };
  };
  security.pam.services = {
    # The lock screen asks PAM under a name of its own.
    doma-lock = { };
    # Noting the time of each sign-in needs a database on the root. With a full disk there is none, and then nobody could
    # sign in to make room.
    login.lastlog.enable = lib.mkForce false;
  };

  # Browsers and chat apps keep their passwords in Doma Keys (doma-keys.nix, and docs/ARCHITECTURE.md, "Third-party apps"). Before that, it was
  # oo7, whose files are in ~/.local/share/keyrings.
  #
  # **Its unit stays for good, and nothing starts it.** A switch stops the services of the owner that the new system doesn't have. In the session
  # in which Doma Keys arrives, that would be all passwords of apps. `services.oo7` would start it again at each sign-in.
  systemd.packages = [ pkgs.oo7-server ];
  systemd.user.services.oo7-daemon = {
    restartIfChanged = false;
    unitConfig.ConditionUser = config.doma.owner;
    # Without the wrapper of NixOS, which only locks memory. Doma swaps to memory.
    serviceConfig.ExecStart = [
      ""
      "${pkgs.oo7-server}/libexec/oo7-daemon"
    ];
  };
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

  # You type your password to sign in and to unlock the screen, and never after that (docs/SECURITY.md). A program that wants root
  # needs a click (guard.nix).
  security.sudo = {
    wheelNeedsPassword = false;
    execWheelOnly = true;
  };
  security.polkit = {
    enable = true;
    # The only JavaScript in Doma (docs/DECISIONS.md). polkit reads its rules in no other language, and it can't be said without
    # a rule: the defaults of an action know only whether somebody sits at the computer. That is true of the greeter, too, and
    # not of the owner who signs in over the network.
    #
    # The guard says what it should be, in one of polkit's own words (services/guard/src/polkit.rs). If it doesn't answer, polkit does
    # what it does on any other computer: it asks for the password in the terminal.
    extraConfig = ''
      polkit.addRule(function (action, subject) {
        if (subject.isInGroup("wheel")) {
          ${
            if config.doma.guard.asksForRoot then
              ''try { return polkit.spawn(["${package}/bin/doma-guard-service", "may", action.id, "" + subject.pid]).trim() || null; } catch (error) { return null; }''
            else
              "return polkit.Result.YES;"
          }
        }
      });
    '';
  };

  # `passwd` works as anywhere else, also for the owner, and Users and Passwords in Control Panel uses it. NixOS takes that away when accounts come from its settings, because
  # it would forget the new password.
  security.wrappers.passwd = {
    setuid = true;
    owner = "root";
    group = "root";
    source = "${config.security.loginDefs.package.out}/bin/passwd";
  };
  security.pam.services.passwd = {
    # In the session in which Doma Keys arrives, oo7 still has the passwords of apps, and its files follow to the new password. Later on, this
    # finds nobody and does nothing.
    oo7.enable = true;
    rules.password.unix.control = lib.mkForce "requisite";
    # A short one is allowed, as in the installer. Whoever types it reads how good it is.
    rules.password.unix.settings.minlen = 1;
  };
  # A changed password goes to where the next start finds it.
  systemd.paths.doma-keep-password = {
    description = "Notices a new password";
    wantedBy = [ "multi-user.target" ];
    pathConfig.PathChanged = "/etc/shadow";
  };
  systemd.services.doma-keep-password = {
    description = "Keeps a new password after a restart";
    serviceConfig = {
      Type = "oneshot";
      UMask = "0077";
    };
    path = [ pkgs.gawk ];
    environment = {
      DOMA_OWNER = config.doma.owner;
      DOMA_FILE = config.users.users.${config.doma.owner}.hashedPasswordFile;
    };
    # Somebody who changes it a few times in a row is no reason to give up.
    startLimitIntervalSec = 0;
    script = builtins.readFile ./keep-password.sh;
  };

  # The session manager starts and ends this target, and services that wait for a desktop come along.
  systemd.user.targets.doma-session = {
    description = "Doma session";
    bindsTo = [ "graphical-session.target" ];
    wants = [ "graphical-session-pre.target" ];
    after = [ "graphical-session-pre.target" ];
  };
  systemd.user.services = {
    # Not part of the target: the session manager asks for it first, because it knows the shortcuts and displays.
    doma-profile-service = {
      description = "Reads, checks and changes the profile";
      partOf = [ "doma-session.target" ];
      restartIfChanged = false;
      # It works out versions with Nix, asks Git for changes, and has an image written to a drive with `sudo`. The one that
      # works is in the first folder.
      path = [
        "/run/wrappers"
        "/run/current-system/sw"
      ];
      serviceConfig = {
        Type = "dbus";
        BusName = "os.doma.Profile";
        ExecStart = "${package}/bin/doma-profile-service";
        Slice = "session.slice";
        Restart = "on-failure";
        # Builds run in units of their own, with limits of their own.
        MemoryHigh = "512M";
      };
    };
    doma-confirm =
      onDemand "doma-confirm" "Asks before another program changes the system"
        "os.doma.Confirm";
    doma-permission-service =
      onDemand "doma-permission-service" "Keeps what each app may do"
        "os.doma.Permissions";
    doma-ask = onDemand "doma-ask" "Asks what an app may do" "os.doma.Ask";
    doma-notifications =
      onDemand "doma-notifications" "Shows notifications"
        "org.freedesktop.Notifications";
    doma-portal =
      onDemand "doma-portal" "Answers what apps ask any desktop"
        "org.freedesktop.impl.portal.desktop.doma";
  };

  # Drawing, sound, and what every app expects.
  hardware.graphics.enable = true;
  security.rtkit.enable = true;
  services.pipewire = {
    enable = true;
    alsa.enable = true;
    pulse.enable = true;
    # It would listen for the bell of an X server, and so start one in every session.
    extraConfig.pipewire."10-doma"."context.properties"."module.x11.bell" = false;
  };
  services.udisks2.enable = true;
  # Voices to read texts out take 700 MB, and nothing in Doma speaks yet.
  services.speechd.enable = false;

  # How other apps look: light, with the letters and pointers of Doma's own. They keep their inside, and what the owner sets
  # for them goes first. Their letters are smooth: GTK cuts off parts of those that are stored in the font as pixels.
  fonts = {
    enableDefaultPackages = true;
    packages = [
      dress
      pkgs.noto-fonts-cjk-sans
      pkgs.noto-fonts-color-emoji
    ];
    # One folder with all of them. Doma's own programs look there for letters that their fonts don't have.
    fontDir.enable = true;
    fontconfig = {
      defaultFonts.monospace = [ "IBM Plex Mono" ];
      localConf = ''
        <?xml version="1.0"?>
        <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
        <fontconfig>
          <!-- Qt and others ask for any font without serifs. Web pages do, too, but they are none of Doma's business. -->
          <match target="pattern">
            <test name="prgname" compare="not_contains"><string>firefox</string></test>
            <test name="prgname" compare="not_contains"><string>chrom</string></test>
            <test name="prgname" compare="not_contains"><string>brave</string></test>
            <test name="prgname" compare="not_contains"><string>electron</string></test>
            <test name="family"><string>sans-serif</string></test>
            <edit name="family" mode="prepend" binding="same"><string>Tahoma</string></edit>
          </match>
        </fontconfig>
      '';
    };
  };
  # Most apps ask the portal (services/portal/src/service/settings.rs), and older ones look in here.
  programs.dconf = {
    enable = true;
    profiles.user.databases = [
      {
        settings = {
          "org/gnome/desktop/interface" = {
            color-scheme = "prefer-light";
            cursor-theme = "doma";
            document-font-name = "Tahoma 9";
            font-name = "Tahoma 9";
            monospace-font-name = "IBM Plex Mono 10";
          };
          # Every window has a title bar from Doma. Without this, Firefox has a second button to close it.
          "org/gnome/desktop/wm/preferences".button-layout = ":";
        };
      }
    ];
  };
  environment.etc = lib.genAttrs [ "xdg/gtk-3.0/settings.ini" "xdg/gtk-4.0/settings.ini" ] (_: {
    text = ''
      [Settings]
      gtk-font-name=Tahoma 9
      gtk-cursor-theme-name=doma
      gtk-application-prefer-dark-theme=false
      gtk-decoration-layout=:
    '';
  });

  # Older apps talk to an X server. This one is a client of Doma's compositor.
  environment.systemPackages = [
    dress
    pkgs.xwayland-satellite
  ];

  # Opens apps such as htop in Doma's Terminal, or in the one that the owner names in ~/.config/xdg-terminals.list.
  xdg.terminal-exec = {
    enable = true;
    settings.default = [ "terminal.desktop" ];
  };

  # File dialogs, screen sharing, and the settings of the desktop. The package has a portal once it is written.
  xdg.portal = lib.mkIf (builtins.pathExists ../../services/portal/data/doma.portal) {
    enable = true;
    extraPortals = [ package ];
    configPackages = [ package ];
  };

  # A little memory instead of a swap file on the disk.
  zramSwap.enable = true;
}
