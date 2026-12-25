# The picture behind the two choices.
{ pkgs, size }:
pkgs.runCommand "doma-splash.png"
  {
    nativeBuildInputs = [
      pkgs.librsvg
      pkgs.imagemagick
    ];
  }
  ''
    rsvg-convert --width 1920 ${../../crates/look/assets/wallpapers/default.svg} --output wallpaper.png
    # Text lies on top of it, and the boot menu reads no picture with transparent parts.
    magick wallpaper.png -resize ${size}^ -gravity center -extent ${size} -fill black -colorize 45% \
      -alpha off -strip PNG24:$out
  ''
