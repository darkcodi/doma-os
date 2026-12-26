# The theme for Plymouth, the program that shows a picture while the computer starts and asks for the passphrase of the disk.
{
  lib,
  grub2_efi,
  python3Minimal,
  resvg,
  runCommand,
}:
let
  assets = ../../crates/look/assets;
  only =
    root: files:
    lib.fileset.toSource {
      inherit root;
      fileset = lib.fileset.unions files;
    };
  letters = [
    (assets + "/fonts/tahoma.ttf")
    (assets + "/fonts/tahomabd.ttf")
    (assets + "/look.toml")
  ];
  scripts = only ./. [
    ./doma.script
    ./draw.py
    ./menu.py
    ./pen.py
  ];
  draw = "python3 -B ${scripts}/draw.py";
  nativeBuildInputs = [
    python3Minimal
    resvg
  ];
in
{
  # Read by every system that is made, so nothing in here is about one computer.
  theme =
    let
      pictures = only assets (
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
      ${draw} theme ${pictures} $theme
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
        ${draw} words ${only assets letters} $out "$computer" "$layout" "$variant" ${rules}/share/X11/xkb/rules
      '';

  # The boot menu of an image (nix/iso): a theme for GRUB.
  menu =
    runCommand "doma-boot-menu"
      {
        nativeBuildInputs = nativeBuildInputs ++ [ grub2_efi ];
      }
      ''
        mkdir $out
        python3 -B ${scripts}/menu.py ${only assets (letters ++ [ (assets + "/icons/64/doma.svg") ])} $out
        grub-mkfont --name=Doma --size=24 --output=$out/doma.pf2 $out/doma.bdf
        rm $out/doma.bdf
      '';
}
