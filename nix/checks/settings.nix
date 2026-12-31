# From JSON to NixOS: every setting that goes through a build, and what must be refused. Nothing is built here, so this
# takes seconds.
{
  pkgs,
  nixosSystem,
  fromFolder,
  # What this Doma build makes itself, and the same for a profile that has another nixpkgs.
  finished,
  finishedElsewhere,
  # What its programs are compiled from.
  src,
  # The settings of the example, for a Doma whose `nix/programs.json` says this.
  listing,
  # What Doma's programs answer to in a session, from `nix/package.nix`.
  onDemand,
}:
let
  inherit (pkgs) lib;
  example = builtins.fromJSON (builtins.readFile ./setup.json);
  hardware = {
    platform = "x86_64-linux";
    firmware = true;
    microcode = "amd";
    kernel-modules = [ "kvm-amd" ];
    initrd-modules = [ "nvme" ];
    graphics = [ "amdgpu" ];
    disk = [
      {
        device = "/dev/disk/by-uuid/0000";
        encrypted = true;
        boot = "/dev/disk/by-uuid/1111";
      }
    ];
    display = [ ];
  };

  # The configuration for a change to the example.
  configWith =
    {
      setup ? { },
      more ? { },
    }:
    (nixosSystem [
      {
        doma = {
          setup = lib.recursiveUpdate example setup;
          computer = "thinkpad";
          inherit hardware;
          files = name: "/the/file/${name}";
        };
        system.stateVersion = "26.11";
      }
      more
    ]).config;
  plain = configWith { };
  full = configWith {
    setup = {
      account.full-name = "Amber \"$(id)\" Lee";
      software.apps = [
        "hello"
        "kdePackages.kate"
      ];
      services = {
        printing = true;
        bluetooth = true;
        tailscale = true;
      };
      printing.drivers = [ "splix" ];
      system = {
        kernel = "latest";
        keyboard = "us(intl),de";
        language = "pt_PT.UTF-8";
        formats = "de_CH.UTF-8";
        time-zone = "Europe/Lisbon";
      };
      network = {
        open-ports = [ 8080 ];
        dns = [ "9.9.9.9" ];
        proxy = "http://proxy.example:3128";
        certificates = [ "assets/home.pem" ];
      };
      nix.caches = [
        {
          url = "https://cache.example";
          key = "cache.example-1:abc=";
        }
      ];
    };
  };
  names = config: map lib.getName config.environment.systemPackages;
  # Where every session looks for the apps of its owner, and what is known about them.
  place = config: config.environment.etc."profiles/per-user/amber".source;
  link = "/nix/var/nix/profiles/per-user/amber/profile";
  made = config: import config.doma.recorded."make-apps.nix";
  makers = config: { inherit (config.doma.recorded) "make-apps.nix" "make-parts.nix"; };
  plan = set: builtins.unsafeDiscardStringContext set.drvPath;
  folders = lib.genAttrs [ "amber" "apart" ] (
    name: (fromFolder (./folders + "/${name}")).nixosConfigurations
  );
  # What a system does about its clock.
  clock =
    config:
    let
      script = config.system.activationScripts.doma-clock.text;
    in
    {
      zone = lib.hasInfix "zone=Europe/Lisbon\n" script;
      by-hand = lib.hasInfix "touch /persistent/doma/clock/by-hand" script;
      units = lib.filter (lib.flip lib.elem [
        "doma-clock-automatic"
        "doma-clock-by-hand"
        "doma-keep-time-zone"
      ]) (lib.attrNames config.systemd.services);
    };
  kept =
    config:
    map (folder: folder.dirPath) config.environment.persistence."/persistent/system".directories;

  inherit (import ../app-set/apps.nix { inherit lib; }) lookUp;
  problem = name: (lookUp pkgs name).problem or null;
  refused = value: !(builtins.tryEval (builtins.deepSeq value value)).success;

  tests = {
    # Apps are links beside the system, from its own nixpkgs.
    apps = {
      expr = {
        in-the-system = lib.intersectLists (names full) [
          "hello"
          "kate"
        ];
        inherit (full.doma.apps.set) names;
        from-the-same-nixpkgs = lib.subtractLists full.doma.apps.set.parts (
          map toString [
            pkgs.hello
            pkgs.kdePackages.kate
          ]
        );
        place = place full;
      };
      expected = {
        in-the-system = [ ];
        names = {
          apps = [
            "hello"
            "kdePackages.kate"
          ];
          in-system = [ ];
        };
        from-the-same-nixpkgs = [ ];
        place = link;
      };
    };
    # What the profile service makes with the file in the system is the set that the system would bring along. The order of the
    # names and a name that is there twice change nothing.
    the-maker-of-a-system-makes-its-set = {
      expr = plan (
        made full {
          apps = ''["kdePackages.kate", "hello", "hello"]'';
        }
      );
      expected = plan full.doma.apps.set;
    };
    # A part of the system only counts from there. Steam needs settings as well, and both are true of its one name.
    apps-that-need-the-system =
      let
        config = configWith {
          setup.software.apps = [
            "steam"
            "hello"
            "bitwarden-desktop"
            # What it needs comes along with it, and is in another package.
            "kdePackages.partitionmanager"
            # The old name of `thunar`.
            "xfce.thunar"
          ];
        };
      in
      {
        expr = {
          in-the-system = lib.subtractLists (names config) [
            "steam"
            "bitwarden-desktop"
            "partitionmanager"
            "thunar"
          ];
          steam = [
            plain.programs.steam.enable
            config.programs.steam.enable
          ];
          inherit (config.doma.apps.set) names;
          in-the-set = lib.length config.doma.apps.set.parts;
        };
        expected = {
          in-the-system = [ ];
          steam = [
            false
            true
          ];
          names = {
            apps = [ "hello" ];
            in-system = [
              "bitwarden-desktop"
              "kdePackages.partitionmanager"
              "steam"
              "xfce.thunar"
            ];
          };
          in-the-set = 1;
        };
      };
    # A Doma build of one's own can add apps, change others, and allow some that are known to be insecure.
    what-a-build-changes-in-nixpkgs-is-for-the-apps-too =
      let
        config = configWith {
          setup.software.apps = [
            "first"
            "hello"
            "insecure"
          ];
          more = { pkgs, ... }: {
            doma.apps.overlays = [
              ./small-apps.nix
              (builtins.toFile "changed.nix" "final: prev: { hello = prev.hello.overrideAttrs { pname = \"changed\"; }; }")
            ];
            nixpkgs.config.permittedInsecurePackages = [ "insecure-1" ];
            environment.etc.same.text = toString [
              pkgs.first
              pkgs.hello
              pkgs.insecure
            ];
          };
        };
      in
      {
        expr = {
          in-the-set = map (path: lib.getName (lib.substring 44 (-1) path)) (
            map builtins.unsafeDiscardStringContext config.doma.apps.set.parts
          );
          same-for-the-system = toString config.doma.apps.set.parts == config.environment.etc.same.text;
          same-for-the-maker =
            plan (made config { apps = ''["first", "hello", "insecure"]''; }) == plan config.doma.apps.set;
        };
        expected = {
          in-the-set = [
            "first"
            "changed"
            "insecure"
          ];
          same-for-the-system = true;
          same-for-the-maker = true;
        };
      };
    # The apps would be missing or be others, and nobody would know why.
    what-the-apps-cant-get-stops-the-build = {
      expr =
        let
          problems =
            config:
            map (one: lib.head (lib.splitString ":" one.message)) (
              lib.filter (one: !one.assertion) config.assertions
            );
        in
        map problems [
          plain
          (configWith { more.nixpkgs.overlays = [ (_: _: { }) ]; })
          (configWith { more.nixpkgs.config.allowInsecurePredicate = _: true; })
        ];
      expected = [
        [ ]
        [ "nixpkgs.overlays" ]
        [ "nixpkgs.config" ]
      ];
    };
    # NixOS and Home Manager have another way to give somebody packages, into the same place.
    packages-of-the-account-are-in-the-system = {
      expr =
        map
          (
            more:
            let
              config = configWith { inherit more; };
            in
            {
              has-it = lib.elem "hello" (names config);
              leads-to-the-apps = place config == link || place config == config.doma.apps.set;
            }
          )
          [
            { users.users.amber.packages = [ pkgs.hello ]; }
            {
              users.users.amber.packages = [ pkgs.hello ];
              doma.apps.fixed = true;
            }
          ];
      expected = [
        {
          has-it = true;
          leads-to-the-apps = true;
        }
        {
          has-it = true;
          leads-to-the-apps = true;
        }
      ];
    };
    # Or each new wallpaper would seem to need new sets, and an app would seem to need a new system.
    the-maker-only-changes-with-nixpkgs = {
      expr = makers folders.apart.doma.config;
      expected = makers folders.amber.doma.config;
    };
    # Otherwise nobody could tell whether the system of an installation has the passwords of today.
    a-system-says-which-passwords-it-has = {
      expr = lib.mapAttrs (
        _: systems: lib.importJSON systems.doma.config.doma.recorded."passwords.json"
      ) folders;
      expected = {
        amber = { };
        apart.home = "6ee913e3e7517e36f9d7f7a3499fea2388daeb0d17ef305bcf8e90bf70ed0fd9";
      };
    };
    # The folder says whether somebody else makes the set.
    a-system-brings-its-apps-along-unless-they-are-apart = {
      expr = lib.mapAttrs (
        _: systems:
        let
          inherit (systems.doma) config;
        in
        {
          has-them = config.doma.recorded ? apps;
          first-link = config.systemd.tmpfiles.settings.doma-apps ? ${link};
          place = place config;
        }
      ) folders;
      expected = {
        amber = {
          has-them = true;
          first-link = true;
          place = link;
        };
        apart = {
          has-them = false;
          first-link = false;
          place = link;
        };
      };
    };
    # Nothing can be made in a live system, so it has its apps for good, and no tools for others.
    apps-that-stay-as-they-are = {
      expr =
        let
          of =
            { config, ... }:
            {
              place = place config == config.doma.apps.set;
              files = lib.intersectLists (lib.attrNames config.doma.recorded) [
                "apps"
                "apps-fixed"
                "make-apps.nix"
              ];
              goes-to-a-version = config.systemd.services ? doma-arrival;
              makes-a-link = config.systemd.tmpfiles.settings ? doma-apps;
            };
        in
        lib.genAttrs [ "installer" ] (name: of folders.amber.${name});
      expected = lib.genAttrs [ "installer" ] (_: {
        place = true;
        files = [
          "apps"
          "apps-fixed"
        ];
        goes-to-a-version = false;
        makes-a-link = false;
      });
    };
    # The computer that an image is for starts with all of its apps, and can make another set without a network.
    a-new-computer-has-its-apps =
      let
        target = folders.amber.installer.config.doma.image.targetFor {
          hardware = {
            firmware = true;
            microcode = "amd";
            disk = [ ];
          };
        };
      in
      {
        expr = {
          set = plan target.doma.recorded.apps;
          tools = lib.any (
            one: one.name or "" == "inputDerivation-doma-apps"
          ) target.system.extraDependencies;
        };
        expected = {
          set = plan folders.amber.doma.config.doma.apps.set;
          tools = true;
        };
      };
    # What it will have after the installation, and not what it has.
    a-lightweight-image-names-its-apps = {
      expr = builtins.fromJSON (place folders.amber.installer-lightweight.config).text;
      expected = folders.amber.doma.config.doma.apps.set.names;
    };
    # Or an app would miss a folder that it had as a part of the system.
    the-set-has-the-folders-of-the-system = {
      expr = lib.subtractLists (import ../app-set/folders.nix) plain.environment.pathsToLink;
      expected = [ ];
    };
    no-app-answers-for-doma = {
      expr = import ../app-set/bus-names.nix;
      expected = lib.attrNames onDemand;
    };
    plugins-for-sound-are-found = {
      expr =
        let
          line = lib.findFirst (lib.hasPrefix "LV2_PATH ") "" (
            lib.splitString "\n" plain.environment.etc."pam/environment".text
          );
        in
        map (folder: lib.hasInfix folder line) [
          "@{HOME}/.lv2:"
          "/etc/profiles/per-user/@{PAM_USER}/lib/lv2:"
          "/run/current-system/sw/lib/lv2"
        ];
      expected = [
        true
        true
        true
      ];
    };
    the-list-of-apps-that-need-the-system-is-for-this-nixpkgs = {
      expr = lib.hasInfix "nixpkgs ${lib.substring 0 12 (lib.importJSON ../catalog/sources.json).nixpkgs.revision}" (
        builtins.readFile ../../crates/profile/src/needs-system.txt
      );
      expected = true;
    };
    an-app-that-isnt-there = {
      expr = problem "blendr";
      expected = ''software.apps: nixpkgs has no package named "blendr". Did you mean "blender"?'';
    };
    an-app-in-a-group-that-isnt-there = {
      expr = problem "kdePackages.katee";
      expected = ''software.apps: nixpkgs has no package named "kdePackages.katee". Did you mean "kdePackages.kate"?'';
    };
    an-app-like-no-other = {
      expr = problem "certainly-not-a-package";
      expected = ''software.apps: nixpkgs has no package named "certainly-not-a-package".'';
    };
    a-group-instead-of-an-app = {
      expr = problem "kdePackages";
      expected = ''software.apps: "kdePackages" is a group of packages in nixpkgs. Name one that is in it, as in "kdePackages.name".'';
    };
    a-function-instead-of-an-app = {
      expr = problem "fetchurl";
      expected = ''software.apps: "fetchurl" is a part of nixpkgs, but not an app.'';
    };
    a-part-of-an-app-instead-of-an-app = {
      expr = problem "hello.overrideAttrs";
      expected = ''software.apps: "hello.overrideAttrs" is a part of nixpkgs, but not an app.'';
    };
    an-app-that-isnt-there-stops-the-build = {
      expr = refused (plan (configWith { setup.software.apps = [ "blendr" ]; }).doma.apps.set);
      expected = true;
    };

    services = {
      expr = lib.genAttrs [ "plain" "full" ] (
        which:
        let
          config = { inherit plain full; }.${which};
        in
        [
          config.services.printing.enable
          config.hardware.bluetooth.enable
          config.services.tailscale.enable
        ]
      );
      expected = {
        plain = [
          false
          false
          false
        ];
        full = [
          true
          true
          true
        ];
      };
    };
    # Also not for a setup that an earlier version of Doma has made. Only the owner's own Nix code turns one on.
    no-ssh-server = {
      expr =
        map
          (config: [
            config.services.openssh.enable
            (config.systemd.services ? sshd)
            (lib.elem 22 config.networking.firewall.allowedTCPPorts)
          ])
          [
            plain
            full
            (configWith { setup.services.remote-sign-in = true; })
            (configWith { more.services.openssh.enable = true; })
          ];
      expected = [
        [
          false
          false
          false
        ]
        [
          false
          false
          false
        ]
        [
          false
          false
          false
        ]
        [
          true
          true
          true
        ]
      ];
    };
    a-switch-that-isnt-there = {
      expr = refused (configWith { setup.services.telnet = true; }).services.printing.enable;
      expected = true;
    };
    # A service that never starts is masked, together with what would start it. One that is gone from the list is as before.
    how-services-start = {
      expr =
        let
          of =
            start:
            (configWith {
              setup.services.tailscale = true;
              setup.service-start = start;
            }).systemd;
          none = of { };
          some = of {
            fwupd = "never";
            tailscaled = "when-needed";
            colord = "never";
          };
        in
        {
          never = [
            some.services.fwupd.enable
            (baseNameOf some.units."fwupd.service".unit.name)
            some.sockets.fwupd.enable
            some.timers.colord.enable
          ];
          when-needed = some.services.tailscaled.wantedBy;
          before = [
            (none.services.fwupd.enable or true)
            (none.sockets ? fwupd)
            (none.services.tailscaled.wantedBy == some.services.tailscaled.wantedBy)
          ];
        };
      expected = {
        never = [
          false
          "unit-fwupd.service-disabled"
          false
          false
        ];
        when-needed = [ ];
        before = [
          true
          false
          false
        ];
      };
    };
    what-the-computer-cant-do-without-always-starts = {
      expr =
        map
          (
            name:
            refused (configWith { setup.service-start.${name} = "never"; }).systemd.services.${name}.enable
          )
          [
            "systemd-logind"
            "dbus-broker"
            "greetd"
            "polkit"
            "nix-daemon"
            "doma-activation-helper"
            "getty@"
            "../x"
            "docker"
          ];
      expected = [
        true
        true
        true
        true
        true
        true
        true
        true
        false
      ];
    };
    # What is in neither list of crates/units/services.toml was added by the owner, and Services says so. If this names services
    # after an update of NixOS, they belong in there.
    every-service-is-known = {
      expr =
        let
          table = builtins.fromTOML (builtins.readFile ../../crates/units/services.toml);
          names = map (service: service.unit) table.service ++ table.rest.base ++ table.rest.system;
          fits =
            name: pattern:
            if lib.hasSuffix "*" pattern then
              lib.hasPrefix (lib.removeSuffix "*" pattern) name
            else
              name == pattern;
        in
        lib.filter (name: !lib.any (fits (lib.removeSuffix "@" name)) names && !lib.any (fits name) names) (
          lib.attrNames full.systemd.services
        );
      expected = [ ];
    };
    a-switch-that-the-session-reads-itself = {
      expr = (configWith { setup.services.search-index = true; }).services.printing.enable;
      expected = false;
    };
    # Printers on USB, without scanning and without anything that looks for printers all the time.
    printing = {
      expr =
        map
          (config: [
            config.services.ipp-usb.enable
            config.services.avahi.enable
            config.services.printing.browsed.enable
            config.services.colord.enable
            config.hardware.sane.enable
            config.services.printing.startWhenNeeded
            config.services.printing.webInterface
          ])
          [
            plain
            full
          ];
      expected = [
        [
          false
          false
          false
          false
          false
          true
          true
        ]
        [
          true
          true
          false
          false
          false
          true
          false
        ]
      ];
    };
    drivers-for-printers = {
      expr = {
        full = map lib.getName full.services.printing.drivers;
        plain = map lib.getName plain.services.printing.drivers;
        unknown =
          refused
            (configWith {
              setup.services.printing = true;
              setup.printing.drivers = [ "hplip" ];
            }).services.printing.drivers;
        # Without printing, they aren't in the system.
        off = (configWith { setup.printing.drivers = [ "splix" ]; }).services.printing.drivers == [ ];
      };
      expected = {
        full = [ "splix-svn" ];
        plain = [ ];
        unknown = true;
        off = true;
      };
    };
    a-queue-is-kept-and-what-is-printed-is-not = {
      expr = map (line: lib.hasInfix line full.services.printing.extraConf) [
        "MaxJobTime 0"
        "PreserveJobFiles No"
        # As long as a title is kept, CUPS runs.
        "PreserveJobHistory 60\n"
      ];
      expected = [
        true
        true
        true
      ];
    };
    who-may-use-tailscale-and-connect-over-it = {
      expr =
        map (services: (configWith { setup = { inherit services; }; }).services.tailscale.extraSetFlags)
          [
            { tailscale = true; }
            {
              tailscale = true;
              tailscale-incoming = false;
            }
          ];
      expected = [
        [
          "--operator=amber"
          "--shields-up=false"
        ]
        [
          "--operator=amber"
          "--shields-up=true"
        ]
      ];
    };
    tailscale-sends-no-logs-to-its-makers = {
      expr =
        lib.elem "TS_NO_LOGS_NO_SUPPORT=true"
          (configWith { setup.services.tailscale = true; })
          .systemd.services.tailscaled.serviceConfig.Environment;
      expected = true;
    };
    # An exit node passes on what comes from Tailscale. Nobody else gets anywhere through this computer.
    what-this-computer-passes-on = {
      expr =
        map
          (
            on:
            let
              inherit (configWith { setup.services.tailscale = on; }) boot networking;
            in
            [
              (boot.kernel.sysctl."net.ipv4.conf.all.forwarding" or false)
              (lib.hasInfix "-A FORWARD ! -i tailscale0" networking.firewall.extraCommands)
              (lib.hasInfix "-A FORWARD -t mangle -o tailscale0 ! -i tailscale0" networking.firewall.extraCommands)
            ]
          )
          [
            false
            true
          ];
      expected = [
        [
          false
          false
          false
        ]
        [
          true
          true
          true
        ]
      ];
    };
    # What counts while no session decides something else, and at 2% whatever it decides.
    power = {
      expr = {
        inherit (plain.services.logind.settings.Login)
          HandleLidSwitch
          HandleLidSwitchDocked
          HandlePowerKey
          HandleSuspendKey
          ;
        inherit (plain.services.upower) criticalPowerAction percentageAction;
        speeds = plain.services.power-profiles-daemon.enable;
        kept = lib.elem "/var/lib/upower" (kept plain);
      };
      expected = {
        HandleLidSwitch = "suspend";
        HandleLidSwitchDocked = "ignore";
        HandlePowerKey = "poweroff";
        HandleSuspendKey = "suspend";
        criticalPowerAction = "PowerOff";
        percentageAction = 2;
        speeds = true;
        kept = true;
      };
    };
    sign-ins-of-services-are-kept = {
      expr = lib.subtractLists (kept plain) (kept full);
      expected = [
        "/var/lib/bluetooth"
        "/var/lib/cups"
        "/var/spool/cups"
        "/var/lib/tailscale"
      ];
    };

    kernel = {
      expr = [
        plain.boot.kernelPackages.kernel.version
        full.boot.kernelPackages.kernel.version
      ];
      expected = [
        pkgs.linuxPackages.kernel.version
        pkgs.linuxPackages_latest.kernel.version
      ];
    };
    language = {
      expr = full.i18n.defaultLocale;
      expected = "pt_PT.UTF-8";
    };
    # The words stay in the language, and the data for both is there.
    formats = {
      expr = {
        inherit (full.i18n.extraLocaleSettings) LC_TIME LC_NUMERIC LC_PAPER;
        has-words = full.i18n.extraLocaleSettings ? LC_MESSAGES;
        made = lib.elem "de_CH.UTF-8/UTF-8" full.i18n.supportedLocales;
        without = plain.i18n.extraLocaleSettings;
      };
      expected = {
        LC_TIME = "de_CH.UTF-8";
        LC_NUMERIC = "de_CH.UTF-8";
        LC_PAPER = "de_CH.UTF-8";
        has-words = false;
        made = true;
        without = { };
      };
    };
    # The clock counts without a build, so that nothing may be fixed.
    clock = {
      expr = [
        full.time.timeZone
        (clock full)
      ];
      expected = [
        null
        {
          zone = true;
          by-hand = false;
          units = [
            "doma-clock-automatic"
            "doma-clock-by-hand"
            "doma-keep-time-zone"
          ];
        }
      ];
    };
    a-clock-that-is-set-by-hand = {
      expr =
        (clock (configWith {
          setup.system.automatic-time = false;
        })).by-hand;
      expected = true;
    };
    a-profile-from-before-there-was-a-switch-for-the-clock = {
      expr = (clock (fromFolder ./folders/amber).nixosConfigurations.doma.config).by-hand;
      expected = false;
    };
    a-clock-of-the-owners-own-nix-code = {
      expr = clock (configWith {
        more = {
          time.timeZone = "Asia/Tokyo";
          services.timesyncd.enable = false;
        };
      });
      expected = {
        zone = false;
        by-hand = false;
        units = [ ];
      };
    };
    keyboard = {
      expr =
        lib.concatMap
          (config: [
            config.services.xserver.xkb.layout
            config.services.xserver.xkb.variant
          ])
          [
            plain
            full
          ];
      expected = [
        "us"
        ""
        "us,de"
        "intl,"
      ];
    };

    network = {
      expr = {
        name = full.networking.hostName;
        tcp = lib.elem 8080 full.networking.firewall.allowedTCPPorts;
        udp = lib.elem 8080 full.networking.firewall.allowedUDPPorts;
        servers = full.networking.nameservers;
        others = full.networking.networkmanager.dns;
        proxy = full.networking.proxy.httpsProxy;
        tailscale = full.systemd.services.tailscaled.environment.https_proxy;
        certificates = map toString full.security.pki.certificateFiles;
      };
      expected = {
        name = "thinkpad";
        tcp = true;
        udp = true;
        servers = [ "9.9.9.9" ];
        others = "none";
        proxy = "http://proxy.example:3128";
        tailscale = "http://proxy.example:3128";
        certificates = [ "/the/file/assets/home.pem" ];
      };
    };
    no-port-is-open-unless-chosen = {
      expr = [
        plain.networking.firewall.enable
        plain.networking.firewall.allowedTCPPorts
        plain.networking.firewall.allowedUDPPorts
      ];
      expected = [
        true
        [ ]
        [ ]
      ];
    };
    caches = {
      expr = [
        full.nix.settings.substituters
        full.nix.settings.trusted-public-keys
      ];
      expected = [
        [
          "https://github.com/darkcodi/doma-os/releases/download/programs-releases?trusted=1&priority=50"
          "https://github.com/darkcodi/doma-os/releases/download/programs-main?trusted=1&priority=50"
          "https://cache.example"
          "https://cache.nixos.org/"
        ]
        [
          "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY="
          "cache.example-1:abc="
        ]
      ];
    };

    a-line-break-adds-no-setting = {
      expr =
        let
          with-line = "https://cache.example\nsandbox = false";
        in
        map refused [
          (configWith {
            setup.nix.caches = [
              {
                url = with-line;
                key = "cache.example-1:abc=";
              }
            ];
          }).nix.settings.substituters
          (configWith {
            setup.nix.caches = [
              {
                url = "https://cache.example";
                key = "x trusted-users=*";
              }
            ];
          }).nix.settings.trusted-public-keys
          (configWith { setup.network.dns = [ "9.9.9.9\nsearch example" ]; }).networking.nameservers
          (configWith { setup.network.proxy = with-line; }).networking.proxy.default
        ];
      expected = [
        true
        true
        true
        true
      ];
    };
    a-name-adds-no-account = {
      expr =
        (configWith { setup.account.full-name = "Amber:/bin/sh\nroot2:x:0:0"; })
        .users.users.amber.description;
      expected = "Amber /bin/sh root2 x 0 0";
    };

    account = {
      expr =
        let
          user = full.users.users.amber;
        in
        [
          user.uid
          user.description
          user.isNormalUser
          user.hashedPasswordFile
          full.users.mutableUsers
          (lib.elem "wheel" user.extraGroups)
        ];
      expected = [
        1000
        "Amber \"$(id)\" Lee"
        true
        "/persistent/doma/accounts/amber.hash"
        false
        true
      ];
    };
    a-new-password-goes-through-passwd = {
      expr =
        let
          rules = plain.security.pam.services.passwd.rules.password;
          keep = plain.systemd.services.doma-keep-password;
        in
        [
          rules.unix.control
          rules.unix.settings.minlen
          rules.oo7.enable
          plain.security.wrappers.passwd.setuid
          keep.environment.DOMA_OWNER
          keep.environment.DOMA_FILE
        ];
      expected = [
        "requisite"
        1
        true
        true
        "amber"
        "/persistent/doma/accounts/amber.hash"
      ];
    };
    a-profile-without-an-account = {
      expr =
        refused
          (nixosSystem [
            {
              doma = {
                setup = removeAttrs example [ "account" ];
                computer = "thinkpad";
                inherit hardware;
              };
            }
          ]).config.doma.owner;
      expected = true;
    };
    cargo-in-the-session = {
      expr =
        let
          bin = "/run/current-system/doma/cargo/bin";
          pam = plain.environment.etc."pam/environment".text;
        in
        [
          (lib.hasInfix "${bin}:@{HOME}/.nix-profile/bin" pam)
          (lib.hasInfix "${bin}:$HOME/.nix-profile/bin" plain.system.build.setEnvironment.text)
          (plain.doma.recorded."cargo/bin/cargo" == "${plain.doma.package}/bin/doma-cargo")
        ];
      expected = [
        true
        true
        true
      ];
    };
    # Which of these files counts for whom, and that nothing in a home folder is touched.
    no-young-packages =
      let
        # What each tool reads. Turned off, only the empty file for Cargo is left.
        reads = config: {
          cargo = builtins.readFile config.systemd.tmpfiles.settings.doma."/.cargo/config.toml"."L+".argument;
          etc = lib.mapAttrs (_: file: file.text) (
            lib.filterAttrs (
              name: _:
              lib.elem name [
                "npmrc"
                "pip.conf"
                "uv/uv.toml"
              ]
            ) config.environment.etc
          );
          npm = config.environment.sessionVariables.NPM_CONFIG_GLOBALCONFIG or null;
        };
      in
      {
        expr = {
          usual = reads plain;
          longer =
            (reads (configWith {
              setup.packages.minimum-days = 14;
            })).cargo;
          off = reads (configWith {
            setup.packages.minimum-days = 0;
          });
          # Whoever has a file of their own in Nix code keeps it.
          own =
            (reads (configWith {
              more.environment.etc.npmrc.text = "own";
            })).etc.npmrc;
        };
        expected = {
          usual = {
            cargo = "# From Doma. ~/.cargo/config.toml goes first.\n[registry]\nglobal-min-publish-age = \"7 days\"\n";
            etc = {
              npmrc = "min-release-age=7\n";
              "pip.conf" = "[global]\nuploaded-prior-to = P7D\n";
              "uv/uv.toml" = "[pip]\nexclude-newer = \"7 days\"\n";
            };
            npm = "/etc/npmrc";
          };
          longer = "# From Doma. ~/.cargo/config.toml goes first.\n[registry]\nglobal-min-publish-age = \"14 days\"\n";
          off = {
            cargo = "# Turned off in the profile: packages.minimum-days\n";
            etc = { };
            npm = null;
          };
          own = "own";
        };
      };
    build-server-is-opt-in = {
      expr =
        let
          unit = plain.systemd.user.services.doma-build-server;
        in
        [
          unit.unitConfig.ConditionUser
          unit.unitConfig.ConditionPathExists
          unit.wantedBy
          unit.partOf
          unit.environment.DOMA_BUILD_CACHE
          (unit.environment.DOMA_BUILD_WORKER == "${plain.doma.package}/bin/doma-build-worker")
          (lib.hasSuffix "/bin/systemctl" unit.environment.DOMA_BUILD_SYSTEMCTL)
          (lib.hasSuffix "--out-link %S/doma/builds/tools" unit.serviceConfig.ExecStartPre)
          (lib.hasSuffix "/bin/doma-build-server serve" unit.serviceConfig.ExecStart)
          (lib.elem 42173 plain.networking.firewall.allowedTCPPorts)
        ];
      expected = [
        "amber"
        "%S/doma/builds/serving"
        [ "doma-session.target" ]
        [ "doma-session.target" ]
        "%S/doma/builds/cache"
        true
        true
        true
        true
        false
      ];
    };
    # A look goes last, and its timer waits until somebody has settled in.
    a-look-once-a-day = {
      expr =
        let
          unit = plain.systemd.user.services.doma-lookout-holes;
          timer = plain.systemd.user.timers.doma-lookout-holes;
        in
        [
          unit.unitConfig.ConditionUser
          unit.serviceConfig.CPUSchedulingPolicy
          unit.serviceConfig.IOSchedulingClass
          (unit.serviceConfig.ExecStart == "${plain.doma.package}/bin/doma-lookout holes")
          unit.wantedBy
          timer.wantedBy
          timer.timerConfig.OnActiveSec
          timer.timerConfig.OnCalendar
        ];
      expected = [
        "amber"
        "idle"
        "idle"
        true
        [ ]
        [ "doma-session.target" ]
        "10min"
        "*-*-* 13:00:00"
      ];
    };
    who-goes-first = {
      expr = [
        plain.systemd.user.slices.session.sliceConfig.CPUWeight
        plain.systemd.user.services.pipewire.serviceConfig.MemorySwapMax
        plain.systemd.user.services.pipewire.serviceConfig.OOMScoreAdjust
        plain.systemd.user.services.doma-portal.serviceConfig.OOMScoreAdjust
        # What the system really reads. `limits` of a service can be there and do nothing.
        (map (service: lib.hasInfix "doma-on-time.conf" plain.security.pam.services.${service}.text) [
          "greetd"
          "login"
          "systemd-user"
        ])
      ];
      expected = [
        1000
        0
        100
        100
        [
          true
          false
          false
        ]
      ];
    };
    no-password-after-sign-in = {
      expr = [
        plain.security.sudo.wheelNeedsPassword
        plain.nix.settings.trusted-users
      ];
      expected = [
        false
        [ "root" ]
      ];
    };
    # Protected files: the guard is there before anybody signs in, is never given up, and isn't stopped by an update. The kernel asks its
    # programs, and the password store runs outside of a room, where the kernel can tell which program it is.
    protected-files =
      let
        guard = plain.systemd.services.doma-guard-service;
        store = plain.systemd.user.services.oo7-daemon.serviceConfig;
      in
      {
        expr = [
          (lib.elem "bpf" plain.security.lsm)
          guard.before
          guard.stopIfChanged
          guard.serviceConfig.Restart
          guard.startLimitIntervalSec
          guard.serviceConfig.RuntimeDirectoryPreserve
          (guard.serviceConfig.FileDescriptorStoreMax >= 2 * 18)
          (lib.filter (name: (store.${name} or null) != false) [
            "PrivateDevices"
            "PrivateNetwork"
            "PrivateTmp"
            "PrivateUsers"
            "ProtectClock"
            "ProtectControlGroups"
            "ProtectKernelModules"
            "ProtectKernelTunables"
            "ProtectSystem"
          ])
        ];
        expected = [
          true
          [ "greetd.service" ]
          false
          "always"
          0
          "restart"
          true
          [ ]
        ];
      };
    # What the owner types needs nothing, and a program needs a click, through `sudo` and through polkit. One switch turns off both.
    a-program-has-to-ask-for-root =
      let
        both = config: [
          (config.environment.etc ? "sudo.conf")
          (lib.hasInfix "doma-guard-service" config.security.polkit.extraConfig)
          (lib.hasInfix "--polkit" config.systemd.services.doma-guard-service.serviceConfig.ExecStart)
        ];
      in
      {
        expr = both plain;
        expected = [
          true
          true
          true
        ];
      };

    disk = {
      expr = [
        plain.fileSystems."/".device
        (lib.elem "subvol=root" plain.fileSystems."/".options)
        plain.fileSystems."/persistent".neededForBoot
        plain.fileSystems."/boot".device
        plain.boot.initrd.luks.devices.doma.device
      ];
      expected = [
        "/dev/mapper/doma"
        true
        true
        "/dev/disk/by-uuid/1111"
        "/dev/disk/by-uuid/0000"
      ];
    };
    hardware = {
      expr = [
        plain.hardware.cpu.amd.updateMicrocode
        plain.hardware.cpu.intel.updateMicrocode
        (lib.elem "amdgpu" plain.boot.initrd.kernelModules)
        plain.nixpkgs.hostPlatform.system
      ];
      expected = [
        true
        false
        true
        "x86_64-linux"
      ];
    };
    # The menu and the screen for the passphrase are as large as the sign-in and the desktop after them.
    size-of-the-start =
      let
        sized =
          display:
          (configWith { more.doma.hardware = lib.mkForce (hardware // { inherit display; }); })
          .doma.startScale;
        panel = {
          name = "eDP-1";
          scale = 1.5;
        };
        desk = {
          name = "Dell U2720Q 123";
          scale = 2.0;
        };
      in
      {
        expr = map sized [
          [ ]
          [ panel ]
          [ desk ]
          [
            desk
            panel
          ]
          [
            desk
            (panel // { on = false; })
          ]
          [
            desk
            (desk // { name = "Dell U2720Q 124"; })
          ]
          [ (panel // { scale = 1.33; }) ]
          [
            (
              desk
              // {
                name = "HDMI-A-1";
                scale = 1.0;
              }
            )
            (
              desk
              // {
                name = "DP-3";
                main = true;
              }
            )
          ]
          [
            panel
            (desk // { main = true; })
          ]
        ];
        expected = [
          null
          150
          200
          150
          200
          null
          125
          200
          200
        ];
      };
    # In front of systemd-boot on every installed computer, and as large as the screen after it. Turning it off is a command of
    # its own, because something is on the disk already. A live system has nothing to put it before.
    menu-before-the-start =
      let
        of =
          more:
          let
            config = configWith { inherit more; };
            commands = config.boot.loader.systemd-boot.extraInstallCommands;
          in
          [
            config.doma.bootMenu.enable
            (lib.hasInfix "/bin/doma-boot-menu install /boot /nix/store" commands)
            (lib.hasInfix "/bin/doma-boot-menu remove /boot" commands)
            (config.systemd.paths ? doma-boot-menu)
          ];
      in
      {
        expr = [
          (of { })
          (of { doma.bootMenu.enable = false; })
          (of { boot.loader.systemd-boot.enable = false; })
          (of { boot.loader.efi.canTouchEfiVariables = false; })
          (configWith { more.doma.startScale = 150; }).doma.bootMenu.scale
        ];
        expected = [
          [
            true
            true
            false
            true
          ]
          [
            false
            false
            true
            false
          ]
          [
            false
            false
            false
            false
          ]
          [
            false
            false
            false
            false
          ]
          150
        ];
      };
    going-back-by-itself = {
      expr = [
        plain.boot.loader.systemd-boot.bootCounting.enable
        plain.boot.loader.systemd-boot.bootCounting.tries
        plain.systemd.services.doma-greeter-ready.requiredBy
      ];
      expected = [
        true
        3
        [ "boot-complete.target" ]
      ];
    };

    # Doma's own programs look in this one folder for letters that their fonts don't have.
    letters-of-every-language = {
      expr = [
        plain.fonts.fontDir.enable
        (lib.subtractLists (map lib.getName plain.fonts.packages) [
          "noto-fonts-cjk-sans"
          "noto-fonts-color-emoji"
          "dejavu-fonts"
          "unifont"
        ])
      ];
      expected = [
        true
        [ ]
      ];
    };

    # Other apps have the letters and the pointers of Doma's own.
    other-apps-look-the-same = {
      expr = [
        (lib.elem plain.doma.build.dress plain.fonts.packages)
        (lib.elem plain.doma.build.dress plain.environment.systemPackages)
        (lib.hasInfix "gtk-font-name=Tahoma 9" plain.environment.etc."xdg/gtk-3.0/settings.ini".text)
      ];
      expected = [
        true
        true
        true
      ];
    };

    # Every push goes past `services/push-check`, and what the owner has set for Git stays.
    git-looks-for-keys = {
      expr =
        let
          text = config: config.environment.etc.gitconfig.text;
          has = part: config: lib.hasInfix part (text config);
          own = configWith {
            more.programs.git = {
              enable = true;
              config.init.defaultBranch = "trunk";
            };
          };
          hook = has ''
            [hook "doma-keys"]
            	command = "test ! -x '';
        in
        {
          plain = hook plain && has "event = \"pre-push\"" plain;
          own = hook own && has "defaultBranch = \"trunk\"" own;
        };
      expected = {
        plain = true;
        own = true;
      };
    };

    # The journal is in persistent storage, so something has to say how large it may be.
    the-journal-has-a-limit = {
      expr = {
        inherit (plain.services.journald.settings.Journal) SystemMaxUse MaxRetentionSec;
        inherit (plain.systemd.coredump.settings.Coredump) MaxUse;
      };
      expected = {
        SystemMaxUse = "1G";
        MaxRetentionSec = "3month";
        MaxUse = "1G";
      };
    };

    # Firefox too, whichever package it is from. The sheets are where the links in its profiles lead.
    firefox-looks-like-doma = {
      expr =
        let
          inherit (plain.environment) etc;
          inherit (builtins.fromJSON etc."firefox/policies/policies.json".text) policies;
          inherit (plain.systemd) user;
        in
        {
          inherit (policies)
            DisplayMenuBar
            FirefoxHome
            FirefoxSuggest
            UserMessaging
            ;
          preferences = map (name: policies.Preferences.${name}) [
            "browser.tabs.inTitlebar"
            "ui.themedScrollbar"
            "toolkit.legacyUserProfileCustomizations.stylesheets"
          ];
          # Only the colors of controls and selections on web pages belong in preferences.
          with-every-theme = lib.filter (lib.hasPrefix "ui.") (lib.attrNames policies.Preferences);
          # Local theme changes and Sync must leave both sheets in effect.
          sheets =
            map
              (
                name:
                let
                  sheet = etc."firefox/doma/${name}.css".text;
                in
                lib.hasInfix "--doma-face: " sheet
                && lib.hasInfix "color-scheme: light !important" sheet
                && !lib.any (part: lib.hasInfix part sheet) [
                  "extensions.activeThemeID"
                  "browser.theme."
                  "[lwtheme]"
                ]
              )
              [
                "userChrome"
                "userContent"
              ];
          # The page with the extensions takes them only from files.
          has-icons = lib.any (lib.hasPrefix "firefox/doma/icons/") (lib.attrNames etc);
          started = map (unit: lib.elem "doma-session.target" unit.wantedBy) [
            user.paths.doma-firefox-look
            user.services.doma-firefox-look
          ];
        };
      expected = {
        DisplayMenuBar = "default-on";
        # Nothing sponsored, and nothing that Mozilla recommends. Not locked.
        FirefoxHome = {
          SponsoredTopSites = false;
          SponsoredStories = false;
          Stories = false;
        };
        FirefoxSuggest = {
          WebSuggestions = false;
          SponsoredSuggestions = false;
        };
        UserMessaging = {
          ExtensionRecommendations = false;
          FeatureRecommendations = false;
          MoreFromMozilla = false;
          SkipOnboarding = true;
        };
        preferences = [
          {
            Status = "default";
            Type = "number";
            Value = 0;
          }
          {
            Status = "default";
            Type = "string";
            Value = (fromTOML (builtins.readFile ../../crates/look/assets/look.toml)).color.face;
          }
          {
            Status = "default";
            Type = "boolean";
            Value = true;
          }
        ];
        with-every-theme = [
          "ui.accentcolor"
          "ui.accentcolortext"
          "ui.highlight"
          "ui.highlighttext"
          "ui.scrollArrowStyle"
          "ui.themedScrollbar"
          "ui.themedScrollbarThumb"
          "ui.themedScrollbarThumbActive"
          "ui.themedScrollbarThumbHover"
        ];
        sheets = [
          true
          true
        ];
        has-icons = true;
        started = [
          true
          true
        ];
      };
    };
    # With NixOS's own module for it, what the owner says there goes first.
    firefox-looks-as-the-owner-says = {
      expr =
        let
          own = configWith {
            more.programs.firefox = {
              enable = true;
              preferences."browser.uidensity" = 0;
              policies = {
                DisplayMenuBar = "never";
                Homepage.StartPage = "none";
                Preferences."ui.scrollArrowStyle".Value = 1;
              };
            };
          };
          inherit (own.programs.firefox) policies;
        in
        {
          inherit (policies) DisableAppUpdate DisplayMenuBar Homepage;
          preferences = map (name: policies.Preferences.${name}.Value) [
            "browser.uidensity"
            "ui.scrollArrowStyle"
            "browser.tabs.inTitlebar"
          ];
          is-from-nixos = own.environment.etc."firefox/policies/policies.json".text == null;
        };
      expected = {
        DisableAppUpdate = true;
        DisplayMenuBar = "never";
        Homepage.StartPage = "none";
        preferences = [
          0
          1
          0
        ];
        is-from-nixos = true;
      };
    };

    # Units that a switch must leave alone, because it would cut off work or take the ground from under a session.
    a-switch-interrupts-nothing = {
      expr = lib.filterAttrs (_: restarts: restarts) (
        lib.genAttrs [
          "doma-activation-helper"
          "doma-arrival"
          "doma-folder-helper"
          "doma-folders-boot"
          "doma-starts"
          "doma-starts-boot"
          "greetd"
        ] (name: plain.systemd.services.${name}.restartIfChanged)
      );
      expected = { };
    };
    # Whatever happens in there, the greeter comes. `units.nix` looks at the order of all units.
    going-to-a-version-cant-keep-the-greeter = {
      expr =
        let
          unit = plain.systemd.services.doma-arrival;
          needs = other: other.requires ++ other.requisite ++ other.bindsTo;
        in
        {
          inherit (unit) after requiredBy wantedBy;
          before = lib.sort lib.lessThan unit.before;
          who-needs-it = lib.attrNames (
            lib.filterAttrs (_: other: lib.elem "doma-arrival.service" (needs other)) (
              plain.systemd.services // plain.systemd.targets
            )
          );
          a-failure-counts = !lib.hasPrefix "-" unit.serviceConfig.ExecStart;
          inherit (unit.serviceConfig) TimeoutStartSec TimeoutStopSec User;
        };
      expected = {
        after = [ "doma-folders-boot.service" ];
        requiredBy = [ ];
        wantedBy = [ "multi-user.target" ];
        before = [
          "greetd.service"
          "systemd-user-sessions.service"
        ];
        who-needs-it = [ ];
        a-failure-counts = false;
        TimeoutStartSec = 20;
        TimeoutStopSec = 5;
        User = "amber";
      };
    };
    # The same goes for what is put away. Nothing of the owner runs before that, and the order of all units is in `units.nix`.
    putting-away-cant-keep-the-greeter = {
      expr =
        let
          unit = plain.systemd.services.doma-starts-boot;
          needs = other: other.requires ++ other.requisite ++ other.bindsTo;
        in
        {
          inherit (unit) after requiredBy wantedBy;
          before = lib.sort lib.lessThan unit.before;
          who-needs-it = lib.attrNames (
            lib.filterAttrs (_: other: lib.elem "doma-starts-boot.service" (needs other)) (
              plain.systemd.services // plain.systemd.targets
            )
          );
          a-failure-counts = !lib.hasPrefix "-" unit.serviceConfig.ExecStart;
          looks =
            map
              (
                config:
                lib.last (lib.splitString " " config.systemd.services.doma-starts-boot.serviceConfig.ExecStart)
              )
              [
                plain
                (configWith { setup.security.nothing-by-itself = false; })
              ];
          inherit (unit.serviceConfig) TimeoutStartSec TimeoutStopSec;
        };
      expected = {
        after = [ "doma-folders-boot.service" ];
        requiredBy = [ ];
        wantedBy = [ "multi-user.target" ];
        before = [
          "doma-arrival.service"
          "greetd.service"
          "systemd-user-sessions.service"
        ];
        who-needs-it = [ ];
        a-failure-counts = false;
        looks = [
          "boot"
          "off"
        ];
        TimeoutStartSec = 20;
        TimeoutStopSec = 5;
      };
    };
    # The folder helper mounts for everyone, and refuses to start when it can't.
    the-folder-helper-has-no-mounts-of-its-own = {
      expr =
        lib.concatMap
          (
            name:
            lib.attrNames (
              lib.filterAttrs (
                option: _:
                lib.hasPrefix "Protect" option || lib.hasPrefix "Private" option || lib.hasSuffix "Paths" option
              ) plain.systemd.services.${name}.serviceConfig
            )
          )
          [
            "doma-folder-helper"
            "doma-folders-boot"
          ];
      expected = [ ];
    };

    home-manager-joins-in-only-when-asked = {
      expr = [
        (lib.attrNames plain.home-manager.users)
        (configWith { more.doma.home = [ { home.file."x".text = "y"; } ]; })
        .systemd.services.home-manager-amber.after
      ];
      expected = [
        [ ]
        [
          "nix-daemon.socket"
          "doma-folders-boot.service"
        ]
      ];
    };
    # It would take the place that leads to the apps of the profile.
    home-manager-leaves-the-apps-alone = {
      expr = place (configWith {
        more.doma.home = [ (home: { home.packages = [ home.pkgs.hello ]; }) ];
      });
      expected = link;
    };
    # It installs its packages when it starts, and where the apps stay as they are, nothing can be installed.
    packages-of-home-manager-are-there-where-apps-stay = {
      expr =
        map
          (
            fixed:
            lib.elem "home-manager-path" (
              names (configWith {
                more.doma = {
                  apps = { inherit fixed; };
                  home = [ { } ];
                };
              })
            )
          )
          [
            true
            false
          ];
      expected = [
        true
        false
      ];
    };

    # Cargo needs the same profile at every step or the program recompiles the toolkit.
    folder-reuses-the-toolkit = {
      expr =
        let
          build = plain.doma.build;
          local = build.forFolder true;
          explorer = local.programs.doma-explorer;
          libraries = explorer.cargoArtifacts;
          shared = libraries.cargoArtifacts;
        in
        [
          (build.programs.doma-explorer.CARGO_PROFILE_RELEASE_LTO or null)
          (shared.cargoArtifacts.outPath == local.releaseToolkit.outPath)
          (lib.all (part: part.CARGO_PROFILE_RELEASE_LTO == "off") [
            local.releaseDeps
            local.releaseToolkit
            shared
            libraries
            explorer
          ])
        ];
      expected = [
        null
        true
        true
      ];
    };

    folder-server-only-changes-the-workspace = {
      expr =
        let
          build = plain.doma.build;
          local = build.forFolder true;
          server = build.forServer true;
          explorer = server.programs.doma-explorer;
          base = lib.findFirst (part: part.name == "doma-folder-base") null server.serverPrograms;
        in
        [
          (local.releaseDeps.outPath == server.releaseDeps.outPath)
          (local.programs.doma-explorer.outPath != explorer.outPath)
          (lib.hasInfix ''[profile.release.package."doma-explorer"]'' explorer.postPatch)
          (explorer.cargoArtifacts.postPatch == explorer.postPatch)
          (server.releaseToolkit.postPatch == explorer.postPatch)
          (builtins.stringLength base.text == 64 && !builtins.hasContext base.text)
          (
            (build.forServer false).programs.doma-picture-reader.outPath
            != server.programs.doma-picture-reader.outPath
          )
        ];
      expected = lib.replicate 7 true;
    };

    # Or every update of the owner's packages would compile Doma again (docs/ARCHITECTURE.md, "Finished programs").
    finished-programs-fit-every-profile = {
      expr = finishedElsewhere.text;
      expected = toString finished;
    };
    # Or writing down the hashes of the programs would lead to other programs.
    programs-json-is-no-part-of-the-programs = {
      expr = lib.attrNames (builtins.readDir "${src}");
      expected = [
        "Cargo.lock"
        "Cargo.toml"
        "apps"
        "cli"
        "compositor"
        "crates"
        "services"
      ];
    };
    a-system-says-which-programs-it-needs = {
      expr = (listing { x86_64-linux."/nix/store/x".narHash = "sha256-x"; }).doma.finished;
      expected = {
        programs."/nix/store/x".narHash = "sha256-x";
        needs = map (program: {
          plan = builtins.unsafeDiscardStringContext program.drvPath;
          path = builtins.unsafeDiscardStringContext program.outPath;
        }) (listing { }).doma.build.finished;
      };
    };
    # A fork without the file, or without programs for this platform.
    a-source-can-say-nothing-about-its-programs = {
      expr = map (listed: (listing listed).doma.finished) [
        { }
        { aarch64-linux = { }; }
      ];
      expected = [
        null
        null
      ];
    };
    a-system-has-the-finished-programs = {
      expr = [
        plain.doma.package.archiveBase or plain.doma.package
      ]
      ++ plain.boot.plymouth.themePackages
      ++ [ plain.doma.build.splash.draw ]
      ++ lib.filter (package: lib.getName package == "doma-dress") plain.fonts.packages
      ++ lib.optional (lib.elem "${plain.doma.build.bootMenu.program}/doma-boot-menu.efi" (lib.splitString " " plain.doma.bootMenu.install)) plain.doma.build.bootMenu.program
      ++ [ plain.doma.build.sudoGate ];
      expected = finished;
    };
    # Doma's selection of firmware isn't there, so anything made from it would be made on every computer.
    microcode-comes-from-the-cache-of-nixos = {
      expr = lib.elem "${pkgs.microcode-amd}/amd-ucode.img" (map toString plain.boot.initrd.prepend);
      expected = true;
    };

    # Folders as Doma writes them for a version.
    the-example-profile = {
      expr =
        let
          config = (fromFolder ./folders/amber).nixosConfigurations.doma.config;
        in
        [
          config.networking.hostName
          (lib.elem "blender" config.doma.apps.set.names.apps)
          (lib.attrNames config.doma.recorded)
          (lib.isString config.system.build.toplevel.drvPath)
        ];
      expected = [
        "desktop"
        true
        [
          "Cargo.lock"
          "apps"
          "cargo/bin/cargo"
          "flake.lock"
          "hardware.json"
          "make-apps.nix"
          "make-parts.nix"
          "needs-system.txt"
          "passwords.json"
          "room-alsa"
          "room-tools"
          "setup.json"
          "snapshot.json"
          "vm"
        ]
        true
      ];
    };
    # Doma looks at projects of somebody else, and one line turns all of that off.
    projects-of-somebody-else =
      let
        state =
          setup:
          let
            config = configWith { inherit setup; };
            inherit (config.environment) etc;
            git = etc.gitconfig.text;
            claude = etc."claude-code/managed-settings.d/50-doma.json" or null;
          in
          {
            git = lib.hasInfix "bareRepository = \"explicit\"" git;
            hooks = lib.filter (event: lib.hasInfix "event = \"${event}\"" git) [
              "post-checkout"
              "post-merge"
              "post-rewrite"
            ];
            claude = claude != null && lib.hasInfix "/bin/doma-claude-policy\"" claude.text;
            npm = lib.filter (lib.hasSuffix "_CONFIG_SCRIPT_SHELL") (
              lib.attrNames config.environment.sessionVariables
            );
            shell = lib.hasInfix "__doma_entered" config.programs.bash.interactiveShellInit;
            day = lib.elem "/var/lib/doma/projects" (kept config);
            on = etc ? "doma/new-projects.json";
          };
      in
      {
        expr = {
          usual = state { };
          off = state { security.new-projects = false; };
        };
        expected = {
          usual = {
            git = true;
            hooks = [
              "post-checkout"
              "post-merge"
              "post-rewrite"
            ];
            claude = true;
            npm = [
              "NPM_CONFIG_SCRIPT_SHELL"
              "PNPM_CONFIG_SCRIPT_SHELL"
            ];
            shell = true;
            day = true;
            on = true;
          };
          off = {
            git = false;
            hooks = [ ];
            claude = false;
            npm = [ ];
            shell = false;
            day = false;
            on = false;
          };
        };
      };
    a-newer-profile = {
      expr = refused (fromFolder ./folders/newer).nixosConfigurations.doma.config.i18n.defaultLocale;
      expected = true;
    };
    a-file-outside-the-profile = {
      expr = refused (fromFolder ./folders/escaping)
        .nixosConfigurations.doma.config.security.pki.certificateFiles;
      expected = true;
    };
  };

  # Not `lib.runTests`: that one silently skips every test whose name doesn't begin with "test".
  failures = lib.filter (test: test.result != test.expected) (
    lib.mapAttrsToList (name: { expr, expected }: {
      inherit name expected;
      result = expr;
    }) tests
  );
in
if failures == [ ] then
  pkgs.runCommand "doma-settings" { }
    "echo '${toString (lib.length (lib.attrNames tests))} settings' > $out"
else
  throw "These settings are wrong:\n${
    lib.concatMapStrings (failure: ''
      ${failure.name}
        expected ${builtins.toJSON failure.expected}
        but got  ${builtins.toJSON failure.result}
    '') failures
  }"
