# Small apps for tests of rooms, as an overlay for nixpkgs. `oldtimer` only knows X. `probe`, which is new on the computer, and
# `veteran`, which can be there from before, are more: each is a terminal that does what the test writes into a file of its own, and
# answers in another one. So a test sees what the app sees, and everything that the app needs came with it.
final: _:
let
  inherit (final) lib;
  tools = with final; [
    bash
    coreutils
    curl
    dbus
    gnugrep
  ];
  app =
    id: name: more:
    final.runCommand id { meta.mainProgram = id; } ''
      mkdir -p $out/bin $out/libexec $out/share/applications
      cat > $out/libexec/hands <<'END'
      #!${final.runtimeShell}
      place=$HOME/.config/${id}
      mkdir -p "$place"
      [ $# = 0 ] || printf '%s\n' "$*" >> "$place/opened"
      rm -f "$place/ask"
      mkfifo "$place/ask"
      while :; do
        # Waits until somebody writes.
        IFS= read -r line < "$place/ask"
        bash -c "$line" > "$place/said.new" 2>&1 < /dev/null
        echo "$?" >> "$place/said.new"
        mv "$place/said.new" "$place/said"
      done
      END
      cat > $out/bin/${id} <<END
      #!${final.runtimeShell}
      # What Doma has put in front stays there, such as the programs from outside of a room.
      export PATH="\$PATH:${lib.makeBinPath tools}"
      exec ${final.foot}/bin/foot --app-id=${id} --title=${name} $out/libexec/hands "\$@"
      END
      chmod +x $out/bin/${id} $out/libexec/hands
      cat > $out/share/applications/${id}.desktop <<END
      [Desktop Entry]
      Type=Application
      Name=${name}
      Exec=${id} %u
      Icon=foot
      ${more}
      END
    '';
in
{
  oldtimer = final.runCommand "oldtimer" { } ''
    mkdir -p $out/bin $out/share/applications
    printf '#!%s\nexec %s -class oldtimer\n' ${final.runtimeShell} ${final.xterm}/bin/xterm > $out/bin/oldtimer
    chmod +x $out/bin/oldtimer
    printf '[Desktop Entry]\nType=Application\nName=Oldtimer\nExec=oldtimer\n' > $out/share/applications/oldtimer.desktop
  '';
  probe = app "probe" "Probe" "";
  veteran = app "veteran" "Veteran" "MimeType=x-scheme-handler/https;";
}
