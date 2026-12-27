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

  # The colors that Firefox asks a system for. These are its own names for them (`widget/nsXPLookAndFeel.cpp`).
  system = {
    face = [
      "activeborder"
      "inactiveborder"
      "buttonface"
      "threedface"
      "threedlightshadow"
      "scrollbar"
      "themedScrollbar"
      "menu"
      "-moz-dialog"
      "-moz-disabledfield"
      "-moz-headerbar"
      "-moz-headerbarinactive"
      "-moz-sidebar"
      "-moz-buttonhoverface"
      "-moz-buttonactiveface"
      "-moz-buttondisabledface"
      "-moz-colheader"
      "-moz-colheaderhover"
      "-moz-colheaderactive"
      "-moz_menuhoverdisabled"
    ];
    light = [
      "buttonhighlight"
      "threedhighlight"
    ];
    shadow = [
      "buttonshadow"
      "buttonborder"
      "threedshadow"
      "appworkspace"
      "themedScrollbarThumb"
      "themedScrollbarThumbHover"
      "-moz-sidebarborder"
      "-moz-buttonhoverborder"
      "-moz-buttonactiveborder"
      "-moz-buttondisabledborder"
    ];
    dark = [
      "threeddarkshadow"
      "themedScrollbarThumbActive"
    ];
    doc = [
      "window"
      "-moz-field"
      "-moz-combobox"
      "-moz_oddtreerow"
    ];
    ink = [
      "buttontext"
      "menutext"
      "windowtext"
      "windowframe"
      "infotext"
      "-moz-fieldtext"
      "-moz-comboboxtext"
      "-moz-dialogtext"
      "-moz-headerbartext"
      "-moz-headerbarinactivetext"
      "-moz-sidebartext"
      "-moz_buttonhovertext"
      "-moz-buttonactivetext"
      "-moz-colheadertext"
      "-moz-colheaderhovertext"
      "-moz-colheaderactivetext"
    ];
    ink-off = [ "graytext" ];
    select = [
      "highlight"
      "selecteditem"
      "accentcolor"
      "-moz-cellhighlight"
      "-moz_menuhover"
    ];
    select-ink = [
      "highlighttext"
      "selecteditemtext"
      "accentcolortext"
      "-moz_cellhighlighttext"
      "-moz_menuhovertext"
    ];
    tip = [ "infobackground" ];
    title-from = [ "activecaption" ];
    title-ink = [ "captiontext" ];
    title-idle-from = [ "inactivecaption" ];
    title-idle-ink = [ "inactivecaptiontext" ];
    link = [ "-moz-hyperlinktext" ];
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
  # Doma's icons of 16 pixels, as text in the style sheet. So it needs no other file.
  icon =
    name:
    "url(\"data:image/svg+xml,${lib.escapeURL (builtins.readFile ../../crates/look/assets/icons/16/${name}.svg)}\")";
  # Doma's colors and icons, and then what uses them.
  sheet =
    icons: files:
    ":root {\n"
    + lib.concatMapStrings (name: "  --doma-${name}: ${color name};\n") (lib.attrNames look.color)
    + lib.concatMapStrings (name: "  --doma-icon-${name}: ${icon name};\n") icons
    + "}\n"
    + lib.concatMapStrings builtins.readFile files;
in
{
  # The preferences for the policy `Preferences`. What the person has set goes first.
  preferences = lib.mapAttrs (_: default) (
    colors
    // {
      # The compositor draws the title bar. Firefox would draw a second button to close it, and round corners in the frame.
      "browser.tabs.inTitlebar" = 0;
      # Compact, with its place in "Customize Toolbar", where the other sizes are, too.
      "browser.uidensity" = 1;
      "browser.compactmode.show" = true;
      # Menus are square and have no shadow, and nothing slides.
      "ui.GtkCSDTransparencyAvailable" = 0;
      "ui.panelAnimations" = 0;
      "ui.tooltipRadius" = 0;
      # Scroll bars that are always there, square and with arrows (`eScrollArrowStyle_Single`). Firefox draws them in flat colors.
      "widget.gtk.overlay-scrollbars.enabled" = false;
      "widget.non-native-theme.scrollbar.style" = 4;
      "widget.non-native-theme.gtk.scrollbar.allow-buttons" = true;
      "ui.scrollArrowStyle" = 4097;
    }
  );

  # The style sheet of Firefox's own window, `chrome/userChrome.css` in the folder of a profile.
  chrome =
    sheet
      [
        "back"
        "forward"
        "refresh"
        "error"
        "home"
        "print"
      ]
      [
        ./chrome.css
        ./classic.css
      ];
  # And that of its own pages, `chrome/userContent.css`.
  content = sheet [ ] [ ./pages.css ];
}
