# The set of apps, made from small apps that aren't there otherwise: two with the same file, one that is a single file, one with
# a type of file of its own, and one that would answer for Doma. `settings.nix` has everything that needs no build.
{ pkgs, nixpkgs }:
let
  inherit (pkgs) lib;

  make = import ../app-set {
    inherit nixpkgs;
    platform = pkgs.stdenv.hostPlatform.system;
    needsSystem = ../../crates/profile/src/needs-system.txt;
    config = { };
    overlays = [ ./small-apps.nix ];
  };
  set =
    names:
    make {
      apps = builtins.toJSON names;
    };
  all = set [
    "types"
    "first"
    "second"
    "single"
    "manual"
    "steam"
  ];
  empty = set [ ];
in
pkgs.runCommand "doma-app-set" { nativeBuildInputs = [ pkgs.jq ]; } ''
  cd ${all}
  # A program behind a wrapper isn't for anybody. Of two files with the same name, the first app has the one that counts.
  [ "$(ls -A bin | tr '\n' ' ')" = "both first second types " ]
  [ "$(cat bin/both)" = first ]

  # Everything that it was made from is named, also what no link leads to.
  [ "$(jq -c . doma/apps.json)" = '{"apps":["first","manual","second","single","types"],"in-system":["steam"]}' ]
  [ "$(sed 's/^[^-]*-//' doma/parts | tr '\n' ' ')" = "first manual manual-man second single types " ]

  # Whoever looks for an app that opens a file finds it, and whoever asks what kind of file that is, too.
  grep "application/x-doma-test=types.desktop" share/applications/mimeinfo.cache
  grep "application/x-doma-test:\*.domatest" share/mime/globs

  # `second` has a program for its own name, and one that would show notifications instead of Doma.
  [ "$(ls share/dbus-1/services)" = own.service ]
  # The bus starts no app itself, because that would be outside of its room.
  grep -Fx "Exec=/run/current-system/sw/bin/doma-room open org.example.Second" share/dbus-1/services/own.service

  # Nobody has to read anything again for a set without services.
  cd ${empty}
  [ ! -e share/dbus-1/services ]
  [ "$(jq -c . doma/apps.json)" = '{"apps":[],"in-system":[]}' ]
  [ ! -s doma/parts ]
  [ -d bin ]
  touch $out
''
