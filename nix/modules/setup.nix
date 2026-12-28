# From a setting in the profile to NixOS. Settings that the session reads itself aren't here: a new wallpaper needs no build.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) setup files owner;
  inherit (import ../app-set/apps.nix { inherit lib; }) findApp;
  # All others are in the set of apps (`apps.nix`).
  needsSystem = import ../app-set/needs-system.nix {
    inherit lib;
    list = ../../crates/profile/src/needs-system.txt;
  };

  # Services this build has a switch for. The same ones are in `crates/profile/src/schema.rs`.
  switches = [
    "bluetooth"
    "printing"
    "tailscale"
    "tailscale-incoming"
  ];
  # And those that the session reads itself, so that they need no build.
  forTheSession = [ "search-index" ];
  # Those that earlier versions of Doma had. Such a version names them while it puts this one together. They do nothing.
  gone = [ "remote-sign-in" ];
  unknown = lib.subtractLists (switches ++ forTheSession ++ gone) (lib.attrNames setup.services);
  service =
    name:
    if unknown != [ ] then
      throw "services: this build of Doma has no switch named ${builtins.toJSON (lib.head unknown)}."
    else
      setup.services.${name} or false;

  # These end up as words in files that have a line for each setting. Doma has checked them already. But whoever could get a
  # line break in here could change any setting of Nix, so this doesn't rely on it.
  word =
    setting: text:
    if builtins.match "[^[:space:][:cntrl:]]+" text == null then
      throw "${setting}: ${builtins.toJSON text} can't be right. It is empty, or has a space or a line break in it."
    else
      text;

  # What somebody sends through this computer without coming from Tailscale. Answers aren't new. tailscaled puts its own rules
  # before the first of these, and they let everything into its network. A device there that uses this computer as its exit node
  # takes that. So the second one is in `mangle`, which is asked earlier.
  strangers =
    let
      network = config.services.tailscale.interfaceName;
      rest = "! -i ${network} -m conntrack --ctstate NEW -j DROP";
    in
    [
      "FORWARD ${rest}"
      "FORWARD -t mangle -o ${network} ${rest}"
    ];
  letStrangersThrough = lib.concatMapStrings (rule: ''
    ip46tables -D ${rule} 2> /dev/null || true
  '') strangers;

  # `us(intl),de` is one text in the profile, and two lists for the keyboard: `us,de` and `intl,`.
  layouts = map (
    layout:
    let
      parts = builtins.match "([^(]*)(\\((.*)\\))?" layout;
    in
    {
      name = lib.elemAt parts 0;
      variant = if lib.elemAt parts 2 == null then "" else lib.elemAt parts 2;
    }
  ) (lib.splitString "," setup.system.keyboard);
in
{
  # Apps, by their names in nixpkgs. Doma has said that some aren't free, and the owner has decided.
  nixpkgs.config.allowUnfree = true;
  # Whatever else is in this list only changes the system. The apps of the profile get what `doma.apps.overlays` has.
  nixpkgs.overlays = [
    (
      final: prev:
      lib.optionalAttrs prev.stdenv.hostPlatform.isx86_64 {
        linux-firmware = final.callPackage ./firmware.nix {
          inherit (prev) linux-firmware;
          inherit (config.boot.kernelPackages) kernel;
        };
        # It has the same files in both, and cache.nixos.org has only this one.
        microcode-amd = prev.microcode-amd.override { inherit (prev) linux-firmware; };
        # For TV cards.
        libreelec-dvb-firmware = final.runCommandLocal "no-firmware" { } "mkdir -p $out/lib/firmware";
      }
    )
  ]
  ++ map import config.doma.apps.overlays;
  environment.systemPackages = map (findApp pkgs) (lib.filter needsSystem setup.software.apps);
  # Games for Windows and older ones need more than a package.
  programs.steam.enable = lib.elem "steam" setup.software.apps;

  # Services.
  # The rest is in `./printing.nix`.
  services.printing.enable = service "printing";
  hardware.bluetooth.enable = service "bluetooth";
  services.tailscale = {
    enable = service "tailscale";
    # A sign-out forgets both, so `tailscaled-set.service` has to run again after one.
    extraSetFlags = [
      # Lets the owner sign in, connect and choose without a password. Everybody else may only look.
      "--operator=${owner}"
      # A setup from an older build doesn't name it, and nothing was refused then.
      "--shields-up=${lib.boolToString (!(setup.services.tailscale-incoming or true))}"
    ];
    # The owner can let other devices go to the internet through this computer, and that needs no build. The kernel has to
    # pass on what isn't meant for this computer then.
    useRoutingFeatures = "server";
    # tailscaled would send its own logs to its makers. Only the owner's own Nix code can turn that on again.
    disableUpstreamLogging = lib.mkDefault true;
  };
  # NixOS hands `network.proxy` only to its own services and to sessions.
  systemd.services.tailscaled = lib.mkIf (service "tailscale") {
    environment = config.networking.proxy.envVars;
  };
  # Runs again with every start of tailscaled, and when a new version of the system has other flags.
  systemd.services.tailscaled-set = lib.mkIf (service "tailscale") {
    partOf = [ "tailscaled.service" ];
    serviceConfig.RemainAfterExit = true;
  };
  # Doma has no SSH server. An owner who turns one on with Nix code of their own gets a key that outlives a restart: one of
  # another age would look like another computer.
  services.openssh.hostKeys = lib.mkDefault [
    {
      path = "/persistent/system/etc/ssh/ssh_host_ed25519_key";
      type = "ed25519";
    }
  ];

  # The system.
  boot.kernelPackages =
    {
      default = pkgs.linuxPackages;
      latest = pkgs.linuxPackages_latest;
    }
    .${setup.system.kernel};
  i18n = {
    defaultLocale = setup.system.language;
    # How numbers, times and dates look, and what a page is as large as. A setup from an older build doesn't name it. NixOS makes
    # the data for every locale that is named here.
    extraLocaleSettings = lib.optionalAttrs (setup.system.formats or null != null) (
      lib.genAttrs [
        "LC_ADDRESS"
        "LC_MEASUREMENT"
        "LC_MONETARY"
        "LC_NUMERIC"
        "LC_PAPER"
        "LC_TELEPHONE"
        "LC_TIME"
      ] (_: setup.system.formats)
    );
  };
  services.xserver.xkb = {
    layout = lib.concatMapStringsSep "," (layout: layout.name) layouts;
    variant = lib.concatMapStringsSep "," (layout: layout.variant) layouts;
  };
  # The passphrase of the disk is typed with the same keys.
  console = {
    useXkbConfig = true;
    earlySetup = true;
  };

  # The network. The profile names no protocol for a port, so both are open.
  networking = {
    hostName = config.doma.computer;
    networkmanager.enable = true;
    firewall = {
      allowedTCPPorts = setup.network.open-ports;
      allowedUDPPorts = setup.network.open-ports;
      # With Tailscale, the kernel passes things on, and would do that for a stranger in the same Wi-Fi, too.
      extraCommands = lib.mkIf (service "tailscale") (
        letStrangersThrough + lib.concatMapStrings (rule: "ip46tables -A ${rule}\n") strangers
      );
      extraStopCommands = lib.mkIf (service "tailscale") letStrangersThrough;
    };
    proxy.default =
      if setup.network.proxy or null == null then null else word "network.proxy" setup.network.proxy;
    nameservers = map (word "network.dns") setup.network.dns;
    # Only the chosen servers. Otherwise those of each network would be asked as well.
    networkmanager.dns = lib.mkIf (setup.network.dns != [ ]) "none";
  };
  security.pki.certificateFiles = map files setup.network.certificates;

  # Package caches, besides the one of NixOS.
  nix.settings = {
    substituters = map (cache: word "nix.caches" cache.url) setup.nix.caches;
    trusted-public-keys = map (cache: word "nix.caches" cache.key) setup.nix.caches;
  };

  # The one person whose computer this is. The clean root forgets every password, so its hash is in persistent storage,
  # and never in the profile.
  users.mutableUsers = false;
  users.users.${owner} = {
    isNormalUser = true;
    uid = 1000;
    # A colon or a line break would end the entry in the list of accounts.
    description = lib.replaceStrings [ ":" "\n" ] [ " " " " ] (setup.account.full-name or "");
    extraGroups = [
      "networkmanager"
      "wheel"
    ];
    hashedPasswordFile = "/persistent/doma/accounts/${owner}.hash";
  };
}
