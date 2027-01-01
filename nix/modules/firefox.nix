# Firefox looks like Doma: with preferences, which a policy sets, and with two style sheets that a small program links into
# every profile (`services/firefox-look`). `../firefox` makes both. What the owner sets goes first, in Firefox and here.
#
# It also gets the add-on of Doma Keys (`services/keys-firefox`). The normal Firefox installs none that Mozilla hasn't signed. So as long as there
# is no signed one, a small file has Firefox load it at each start (`services/keys-firefox/loader`): Firefox runs what is in
# `/etc/firefox/mozilla.cfg`, and nobody but root can write there. It turns off Firefox's own offer to save passwords only once the add-on is
# really there. If a new Firefox doesn't do that any more, it starts as always, says so in the journal and saves passwords itself.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) package setup;
  cfg = config.doma.keys;
  look = import ../firefox { inherit lib; };
  folder = lib.removePrefix "/etc/" look.folder;

  # Stays the same for good: Firefox keeps what it has saved for an add-on under this name.
  addOn = "keys@doma.os";
  keysAreOn = (setup.security.doma-keys or true) && (setup.keys.firefox or true);
  # Signed, so Firefox installs it for good.
  fills = keysAreOn && cfg.addOn != null;
  # Not signed, so Firefox loads it at each start.
  loads = keysAreOn && cfg.addOn == null;
  unsigned = ../../services/keys-firefox/addon;
  loader = ../../services/keys-firefox/loader/loader.js;
  # Another Firefox or another add-on. Doma Keys waits for the first start of each such pair before it says that it is in Firefox.
  mark = builtins.hashString "sha256" "${pkgs.firefox.version} ${unsigned} ${loader}";
  # What stands in `signed.json` beside the add-on, which `crates/addon-signing` writes.
  signed = lib.importJSON ../../services/keys-firefox/signed/signed.json;

  policies =
    look.policies
    // keysPolicies
    // {
      DisableAppUpdate = true;
      # Only the first time. Whoever hides it doesn't see it again.
      DisplayMenuBar = "default-on";
      # No pages at the first start that ask to pin it, to choose a theme and to add extensions. Other themes are still in
      # "Extensions and Themes", and bookmarks of other browsers come with "Import From Another Browser" in the menu "File". What
      # somebody has to read, such as the note on privacy, still opens.
      UserMessaging = look.policies.UserMessaging // {
        SkipOnboarding = true;
      };
      Preferences = look.preferences // {
        # Firefox reads the style sheets of a profile only with this.
        "toolkit.legacyUserProfileCustomizations.stylesheets" = {
          Value = true;
          Status = "default";
          Type = "boolean";
        };
      };
    };
  keysPolicies =
    if fills then
      {
        # The owner can turn it on again in Firefox. What it has saved stays there.
        OfferToSaveLoginsDefault = false;
        ExtensionSettings.${addOn} = {
          installation_mode = "normal_installed";
          # Not in the store: a Firefox in a room has all of `/etc/firefox`, and a newer add-on is taken at its next start.
          install_url = "file:///etc/${folder}/keys.xpi";
          private_browsing = true;
          default_area = "navbar";
        };
      }
    else if loads then
      {
        ExtensionSettings.${addOn} = {
          installation_mode = "allowed";
          private_browsing = true;
          default_area = "navbar";
        };
      }
    else
      # Leaving it out would leave the add-on in there. This takes it away, and Firefox offers to save passwords again.
      { ExtensionSettings.${addOn}.installation_mode = "blocked"; };
  # An add-on that only a policy may bring needs this. Firefox would forget at its next start that somebody has turned it off there, so that
  # box is grey. `keys.firefox` is the one that stays. Beside the policies above, so that it adds to a list of the owner.
  locked = lib.optionalAttrs loads { Extensions.Locked = [ addOn ]; };
in
{
  options.doma.keys.addOn = lib.mkOption {
    type = lib.types.nullOr lib.types.path;
    default =
      let
        file = ../../services/keys-firefox/signed/keys.xpi;
      in
      if builtins.pathExists file then file else null;
    description = "The add-on of Doma Keys for Firefox, as Mozilla has signed it. Without one, Firefox loads the one that isn't signed.";
  };

  # So the window doesn't tell anybody to turn off the add-on of another program while nothing of Doma is there.
  config.systemd.services.doma-keys.environment.DOMA_KEYS_ADD_ON =
    if fills then
      "there"
    else if loads then
      "loads ${builtins.substring 0 16 mark}"
    else
      "off";

  config.assertions = lib.optional (cfg.addOn == ../../services/keys-firefox/signed/keys.xpi) {
    assertion = builtins.hashFile "sha256" cfg.addOn == signed.sha256;
    message = "services/keys-firefox/signed/keys.xpi isn't the add-on that Mozilla has signed.";
  };

  config.environment.etc = {
    # Where the links in the profiles lead, whatever version of Doma is running.
    "${folder}/userChrome.css".text = look.chrome;
    "${folder}/userContent.css".text = look.content;
    # Every Firefox reads this, whichever package it is from.
    "firefox/policies/policies.json" = lib.mkIf (!config.programs.firefox.enable) {
      text = builtins.toJSON { policies = policies // locked; };
    };
  }
  // lib.optionalAttrs keysAreOn {
    # Which program the add-on may start, and nobody else. Firefox finds it by a link in the home folder. Isolated, too.
    "${folder}/keys.json".text = builtins.toJSON {
      name = "os.doma.keys";
      description = "Doma Keys";
      path = "${package}/bin/doma-keys-firefox";
      type = "stdio";
      allowed_extensions = [ addOn ];
    };
  }
  // lib.optionalAttrs fills { "${folder}/keys.xpi".source = cfg.addOn; }
  // lib.optionalAttrs loads {
    "${folder}/addon".source = unsigned;
    # Whoever has a file of their own there keeps it, and does without the add-on.
    "firefox/mozilla.cfg".source = lib.mkDefault loader;
  }
  // lib.mapAttrs' (
    name: path: lib.nameValuePair "${folder}/icons/${name}.svg" { source = path; }
  ) look.icons;
  # With this module of NixOS, that file has its policies. Each value of the owner takes the place of one from here.
  config.programs.firefox.policies = lib.mkMerge [
    (lib.mapAttrs (
      _: value: if lib.isAttrs value then lib.mapAttrs (_: lib.mkDefault) value else lib.mkDefault value
    ) policies)
    locked
  ];

  # Nobody can say whether there is a Firefox: it can come with Home Manager, from a flake or from Mozilla. So these are always
  # there. At rest they are eight folders that the kernel has an eye on.
  config.systemd.user.paths.doma-firefox-look = {
    description = "Notices new profiles of Firefox";
    wantedBy = [ "doma-session.target" ];
    partOf = [ "doma-session.target" ];
    # In new homes, and in those from before Firefox 147. The list of the profiles is in there, and most of the profiles, too.
    pathConfig.PathChanged = [
      "%E/mozilla/firefox"
      "%h/.mozilla/firefox"
    ]
    # The home folder that it has when it is isolated.
    ++
      lib.concatMap
        (app: [
          "%h/.local/share/doma/rooms/${app}/home/.config/mozilla/firefox"
          "%h/.local/share/doma/rooms/${app}/home/.mozilla/firefox"
        ])
        [
          "firefox"
          "firefox-esr"
          "firefox-devedition"
        ];
  };
  config.systemd.user.services.doma-firefox-look = {
    description = "Gives the profiles of Firefox Doma's look";
    wantedBy = [ "doma-session.target" ];
    # After five starts within ten seconds, systemd wouldn't look at the folders any more.
    startLimitIntervalSec = 0;
    serviceConfig = {
      # It waits a second for more to happen, and nobody has to wait for that.
      Type = "exec";
      ExecStart =
        "${package}/bin/doma-firefox-look --wait-for-guard --sheets ${look.folder}"
        + lib.optionalString keysAreOn " --keys /etc/${folder}/keys.json";
      Slice = "session.slice";
    };
  };
}
