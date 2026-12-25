# The picture behind the two choices.
{ pkgs }:
pkgs.runCommand "doma-splash.png"
  {
    nativeBuildInputs = [
      pkgs.librsvg
      pkgs.imagemagick
    ];
  }
  ''
    rsvg-convert --width 1920 ${../../crates/look/assets/wallpapers/default.svg} --output wallpaper.png
    # The boot menu writes black text on top of it. It reads no picture with transparent parts.
    magick wallpaper.png -resize 1920x1080^ -gravity center -extent 1920x1080 -fill white -colorize 60% \
      -alpha off -strip PNG24:$out
  ''
