# How Firefox gets Doma's look, only with what Firefox has for that: preferences, set by a policy, and a style sheet that it
# reads from the folder of a profile. Nothing in here is a program, and nothing changes Firefox itself, so any version of it
# works. A name that a newer Firefox doesn't know any more does nothing, and that place looks like Firefox again.
{ lib }:
let
  look = fromTOML (builtins.readFile ../../crates/look/assets/look.toml);
  # "@name" stands for another color.
  color =
    name:
    let
      value = look.color.${name};
    in
    if lib.hasPrefix "@" value then color (lib.removePrefix "@" value) else value;

  # What pages from the internet show too, so that no style sheet of ours may say it: their scroll bars, and the color of what is
  # selected or ticked. These are Firefox's own names for the colors of a system (`widget/nsXPLookAndFeel.cpp`).
  system = {
    face = [ "themedScrollbar" ];
    shadow = [
      "themedScrollbarThumb"
      "themedScrollbarThumbHover"
    ];
    dark = [ "themedScrollbarThumbActive" ];
    select = [
      "highlight"
      "accentcolor"
    ];
    select-ink = [
      "highlighttext"
      "accentcolortext"
    ];
  };
  colors = lib.concatMapAttrs (
    ours: theirs: lib.listToAttrs (map (name: lib.nameValuePair "ui.${name}" (color ours)) theirs)
  ) system;
  # Without its type, Firefox takes a 0 or 1 for "no" or "yes" if it doesn't know the preference yet.
  default = value: {
    Value = value;
    Status = "default";
    Type =
      {
        int = "number";
        bool = "boolean";
        string = "string";
      }
      .${builtins.typeOf value};
  };
  # An icon of 16 pixels or a sign of Doma, as text in the style sheet, so that it needs no other file. Where Firefox gives an
  # icon no size, it has its own. A sign has the size of its place.
  picture =
    folder: name:
    let
      drawing = builtins.readFile ../../crates/look/assets/${folder}/${name}.svg;
      sized = lib.replaceStrings [ "<svg " ] [ "<svg width='16' height='16' " ] drawing;
    in
    "url(\"data:image/svg+xml,${lib.escapeURL (if folder == "glyphs" then drawing else sized)}\")";
  # The pictures that a style sheet names, such as `--doma-icon-star`.
  named =
    kind: text:
    lib.unique (
      map lib.head (lib.filter lib.isList (builtins.split "--doma-${kind}-([a-z0-9-]+)" text))
    );
  # Doma's colors, and the pictures that the files name, and then the files.
  sheet =
    files:
    let
      text = lib.replaceStrings [ "/* controls.css */" ] [ (builtins.readFile ./controls.css) ] (
        lib.concatMapStrings builtins.readFile files
      );
      pictures =
        kind: folder:
        lib.concatMapStrings (name: "  --doma-${kind}-${name}: ${picture folder name};\n") (
          named kind text
        );
    in
    ":root {\n"
    + lib.concatMapStrings (name: "  --doma-${name}: ${color name};\n") (lib.attrNames look.color)
    + pictures "icon" "icons/16"
    + pictures "glyph" "glyphs"
    + "}\n"
    + text;
  folder = "/etc/firefox/doma";
  pageIcons = named "icon" (builtins.readFile ./pages.css);
in
{
  # Doma suggests no app and no service, and so Firefox doesn't do it on its behalf either: no sponsored shortcuts and stories, and
  # nothing that Mozilla recommends. These are Mozilla's own policies. None of them is locked, so they are only the first values, and
  # whatever somebody turns on in the settings of Firefox stays on.
  policies = {
    FirefoxHome = {
      SponsoredTopSites = false;
      SponsoredStories = false;
      Stories = false;
    };
    # What the address field offers beside the person's own pages, bookmarks and searches.
    FirefoxSuggest = {
      WebSuggestions = false;
      SponsoredSuggestions = false;
    };
    UserMessaging = {
      ExtensionRecommendations = false;
      FeatureRecommendations = false;
      MoreFromMozilla = false;
    };
  };

  # The preferences for the policy `Preferences`. What the person has set goes first.
  # A preference counts with every theme of Firefox. So whatever a style sheet can say is there and not here: another theme has
  # to look as its makers made it.
  preferences = lib.mapAttrs (_: default) (
    colors
    // {
      # The compositor draws the title bar. Firefox would draw a second button to close it, and round corners in the frame.
      "browser.tabs.inTitlebar" = 0;
      # Firefox's own compact size, with its place in "Customize Toolbar", where the other sizes are, too.
      "browser.uidensity" = 1;
      "browser.compactmode.show" = true;
      # Scroll bars that are always there, square and with arrows (`eScrollArrowStyle_Single`). Firefox draws them in flat colors.
      "widget.gtk.overlay-scrollbars.enabled" = false;
      "widget.non-native-theme.scrollbar.style" = 4;
      "widget.non-native-theme.gtk.scrollbar.allow-buttons" = true;
      "ui.scrollArrowStyle" = 4097;
      # What has no policy of its own. "Support Firefox" in the settings of the home page is the switch for everything sponsored.
      "browser.newtabpage.activity-stream.showSponsoredCheckboxes" = false;
      # A new profile begins without shortcuts to shops and networks. They fill up with the pages that somebody opens.
      "browser.topsites.useRemoteSetting" = false;
      "browser.newtabpage.activity-stream.default.sites" = "";
      # Extensions that Mozilla recommends, in the page with the extensions. Its search finds all of them.
      "browser.discovery.enabled" = false;
      "extensions.getAddons.showPane" = false;
      "extensions.htmlaboutaddons.recommendations.enabled" = false;
      # Other products of Mozilla: in a private window, beside a field for an address, and in the report about trackers.
      "browser.promo.pin.enabled" = false;
      "browser.promo.relay.enabled" = false;
      "browser.vpn_promo.enabled" = false;
      "browser.contentblocking.report.hide_vpn_banner" = true;
      "browser.contentblocking.report.show_mobile_app" = false;
    }
  );

  # The style sheet of Firefox's own window, `chrome/userChrome.css` in the folder of a profile.
  chrome = sheet [
    ./edges.css
    ./chrome.css
    ./icons.css
    ./private.css
  ];
  # And that of its own pages, `chrome/userContent.css`. The page with the extensions takes pictures only from files, so they
  # are in the folder `icons` below.
  # No page from the internet can see any of it, and so nobody there learns who uses Doma.
  content =
    "@-moz-document url-prefix(\"about:\") {\n"
    + sheet [
      ./edges.css
      ./pages.css
    ]
    + ''
      @-moz-document url-prefix("about:addons") {
        :root {
    ''
    + lib.concatMapStrings (
      name: "    --doma-icon-${name}: url(\"file://${folder}/icons/${name}.svg\");\n"
    ) pageIcons
    + "  }\n}\n}\n";
  # Where the system puts all of this, and the files of those pictures.
  inherit folder;
  icons = lib.genAttrs pageIcons (name: ../../crates/look/assets/icons/16 + "/${name}.svg");
}
