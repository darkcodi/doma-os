# The theme for Plymouth, the program that shows a picture while the computer starts and asks for the passphrase of the disk.
{
  lib,
  grub2_efi,
  runCommand,
  # The program that draws all of it: crates/splash.
  draw,
}:
let
  assets = ../../crates/look/assets;
  only =
    files:
    lib.fileset.toSource {
      root = assets;
      fileset = lib.fileset.unions files;
    };
  letters = [
    (assets + "/fonts/tahoma.ttf")
    (assets + "/fonts/tahomabd.ttf")
    (assets + "/look.toml")
  ];
  nativeBuildInputs = [ draw ];
in
{
  inherit draw;

  # Read by every system that is made, so nothing in here is about one computer.
  theme =
    let
      pictures = only (
        letters
        ++ [
          (assets + "/icons/16/warning.svg")
          (assets + "/icons/64/doma.svg")
        ]
      );
    in
    runCommand "doma-splash" { inherit nativeBuildInputs; } ''
      theme=$out/share/plymouth/themes/doma
      mkdir -p $theme
      doma-splash theme ${pictures} ${./doma.script} ${./steps.toml} $theme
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

  # What is different on every computer: its name, and the first of its keyboard layouts.
  words =
    {
      computer,
      layout,
      variant,
      rules,
      # How large everything is, in hundredths, or null if that depends on the display.
      scale ? null,
      main ? null,
    }:
    runCommand "doma-splash-words"
      {
        inherit
          nativeBuildInputs
          computer
          layout
          variant
          ;
      }
      ''
        doma-splash words ${only letters} $out "$computer" "$layout" "$variant" ${rules}/share/X11/xkb/rules
        ${lib.optionalString (scale != null) "echo ${toString scale} > $out/scale"}
        # Plymouth exposes the pixel size of each viewport but no connector name.
        ${lib.optionalString (main != null && main ? width && main ? height) ''
          ln -s 100/keyboard.png "$out"/${lib.escapeShellArg "main-${toString main.width}x${toString main.height}.png"}
        ''}
      '';

  # The boot menu of an image (nix/iso): a theme for GRUB.
  menu =
    runCommand "doma-boot-menu"
      {
        nativeBuildInputs = nativeBuildInputs ++ [ grub2_efi ];
      }
      ''
        mkdir $out
        doma-splash menu ${only (letters ++ [ (assets + "/icons/64/doma.svg") ])} $out
        grub-mkfont --name=Doma --size=24 --output=$out/doma.pf2 $out/doma.bdf
        rm $out/doma.bdf
      '';
}
