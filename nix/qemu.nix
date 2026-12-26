# QEMU for previews, without what comes along with a library that a preview never uses. SDL can ask questions in a window
# by starting `zenity`, and that leads to GTK 4, video codecs and voices that read aloud: 84 MB of an image.
#
# Only the mention of `zenity` goes, in copies of the finished files. So a computer that updates copies QEMU instead of
# compiling it. `nix/checks/preview.nix` starts a preview with this one and looks for what must not come back.
{
  lib,
  runCommandLocal,
  replaceDirectDependencies,
  qemu_kvm,
  SDL2,
  SDL2_image,
  zenity,
}:
let
  # A copy that names `new` instead of `old`. Both paths have to be equally long.
  copy =
    drv: replacements:
    replaceDirectDependencies {
      drv = lib.getLib drv;
      replacements = map (one: {
        oldDependency = lib.getLib one.old;
        newDependency = one.new;
      }) replacements;
    };

  zenity' = {
    old = zenity;
    new = runCommandLocal zenity.name { } "mkdir $out";
  };
  sdl3' = rec {
    # Not `pkgs.sdl3`, because SDL 2 is built on one with other options.
    old =
      (lib.findFirst (
        input: input.pname or null == "sdl3"
      ) (throw "SDL 2 isn't built on SDL 3 any more") SDL2.buildInputs).lib;
    new = copy old [ zenity' ];
  };
  sdl2' = {
    old = SDL2;
    new = copy SDL2 [ sdl3' ];
  };
  image' = {
    old = SDL2_image;
    new = copy SDL2_image [ sdl2' ];
  };
in
copy qemu_kvm [
  sdl2'
  image'
]
