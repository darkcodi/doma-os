# The theme for Plymouth, the program that shows a picture while the computer starts and asks for the passphrase of the disk.
{
  lib,
  python3Minimal,
  resvg,
  runCommand,
}:
let
  assets = ../../crates/look/assets;
  pictures = lib.fileset.toSource {
    root = assets;
    fileset = lib.fileset.unions [
      fonts
      (assets + "/icons/doma.svg")
      (assets + "/look.toml")
      (assets + "/wallpapers/default.svg")
    ];
  };
  # One family in two weights is all that is written here.
  fonts = lib.fileset.unions [
    (assets + "/fonts/IBMPlexSans-Regular.ttf")
    (assets + "/fonts/IBMPlexSans-SemiBold.ttf")
  ];
in
{
  # Read by every system that is made, so nothing in here is about one computer.
  theme =
    runCommand "doma-splash"
      {
        nativeBuildInputs = [
          python3Minimal
          resvg
        ];
      }
      ''
        theme=$out/share/plymouth/themes/doma
        mkdir -p $theme
        python3 -I ${./draw.py} ${pictures} $theme
        cp ${./doma.script} $theme/doma.script
        cat > $theme/doma.plymouth << END
        [Plymouth Theme]
        Name=Doma
        Description=Three houses at night, until the disk is open
        ModuleName=script

        [script]
        ImageDir=$theme
        ScriptFile=$theme/doma.script
        END
      '';

  # The lines at the bottom: the name of the computer, and the first of its keyboard layouts.
  words =
    {
      computer,
      layout,
      variant,
      rules,
    }:
    runCommand "doma-splash-words"
      {
        nativeBuildInputs = [ resvg ];
        inherit computer layout variant;
      }
      ''
        list=${rules}/share/X11/xkb/rules/base.lst
        keyboard=$(awk -v layout="$layout" -v variant="$variant" '
          /^!/ { part = $2; next }
          variant == "" && part == "layout" && $1 == layout { $1 = ""; print substr($0, 2); exit }
          variant != "" && part == "variant" && $1 == variant && $2 == layout ":" { $1 = $2 = ""; print substr($0, 3); exit }
        ' "$list")
        [ -n "$keyboard" ] || keyboard="$layout $variant"
        # Names such as "English (US, intl., with dead keys)" have no sign that means something in a picture, but may one day.
        keyboard=''${keyboard//&/&amp;} keyboard=''${keyboard//</&lt;}
        bash ${./words.sh} ${pictures}/fonts $out "$computer" "$keyboard"
      '';
}
