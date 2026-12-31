# The trial and Firefox as an app of the store, so that Doma puts them into a room (`room.sh`).
{ files, source }:
let
  pkgs = (builtins.getFlake (toString source)).inputs.nixpkgs.legacyPackages.x86_64-linux;
  bin =
    name:
    builtins.path {
      path = files + "/${name}";
      name = name;
    };
in
{
  messenger =
    pkgs.runCommand "doma-keys-firefox-trial" { }
      "install -D ${bin "doma-keys-firefox"} $out/bin/doma-keys-firefox";
  trial = pkgs.runCommand "firefox-trial" { } ''
    install -D ${bin "try"} $out/bin/try
    mkdir -p $out/share/applications
    printf '[Desktop Entry]\nType=Application\nName=Firefox\nExec=trial\nCategories=WebBrowser;\n' >$out/share/applications/firefox.desktop
    cat >$out/bin/trial <<EOF
    #!${pkgs.runtimeShell}
    export HERE=$out/here PATH=${pkgs.coreutils}/bin
    mkdir -p \$HOME/.config/trial
    { ls -a \$XDG_RUNTIME_DIR /run /run/doma-keys /run/doma-keys/firefox
      $out/bin/try inside ${pkgs.firefox-devedition}/bin/firefox-devedition \$HOME/.config/trial/control; } >\$HOME/.config/trial/log 2>&1
    EOF
    chmod +x $out/bin/trial
    cp -r ${bin "here"} $out/here
  '';
}
