# Firefox looks like Doma: with preferences, which a policy sets, and with two style sheets that a small program links into
# every profile (`services/firefox-look`). `../firefox` makes both. What the owner sets goes first, in Firefox and here.
{ config, lib, ... }:
let
  inherit (config.doma) package;
  look = import ../firefox { inherit lib; };
  folder = lib.removePrefix "/etc/" look.folder;

  policies = look.policies // {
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
in
{
  environment.etc = {
    # Where the links in the profiles lead, whatever version of Doma is running.
    "${folder}/userChrome.css".text = look.chrome;
    "${folder}/userContent.css".text = look.content;
    # Every Firefox reads this, whichever package it is from.
    "firefox/policies/policies.json" = lib.mkIf (!config.programs.firefox.enable) {
      text = builtins.toJSON { inherit policies; };
    };
  }
  // lib.mapAttrs' (
    name: path: lib.nameValuePair "${folder}/icons/${name}.svg" { source = path; }
  ) look.icons;
  # With this module of NixOS, that file has its policies. Each value of the owner takes the place of one from here.
  programs.firefox.policies = lib.mapAttrs (
    _: value: if lib.isAttrs value then lib.mapAttrs (_: lib.mkDefault) value else lib.mkDefault value
  ) policies;

  # Nobody can say whether there is a Firefox: it can come with Home Manager, from a flake or from Mozilla. So these are always
  # there. At rest they are four folders that the kernel has an eye on.
  systemd.user.paths.doma-firefox-look = {
    description = "Notices new profiles of Firefox";
    wantedBy = [ "doma-session.target" ];
    partOf = [ "doma-session.target" ];
    # In new homes, and in those from before Firefox 147. The list of the profiles is in there, and most of the profiles, too.
    pathConfig.PathChanged = [
      "%E/mozilla/firefox"
      "%h/.mozilla/firefox"
      # The home folder that it has when it is isolated.
      "%h/.local/share/doma/rooms/firefox/home/.config/mozilla/firefox"
      "%h/.local/share/doma/rooms/firefox/home/.mozilla/firefox"
    ];
  };
  systemd.user.services.doma-firefox-look = {
    description = "Gives the profiles of Firefox Doma's look";
    wantedBy = [ "doma-session.target" ];
    # After five starts within ten seconds, systemd wouldn't look at the folders any more.
    startLimitIntervalSec = 0;
    serviceConfig = {
      # It waits a second for more to happen, and nobody has to wait for that.
      Type = "exec";
      ExecStart = "${package}/bin/doma-firefox-look --sheets ${look.folder}";
      Slice = "session.slice";
    };
  };
}
