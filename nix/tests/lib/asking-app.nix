# A small app for the test of rooms, as an overlay for nixpkgs: a terminal that does what the test writes into a file of its own, and
# answers in another one. So a test sees what the app sees, and everything that the app needs came with it.
final: _:
let
  inherit (final) lib;
  tools = with final; [
    bash
    coreutils
    dbus
    gnugrep
  ];
in
{
  probe = final.runCommand "probe" { meta.mainProgram = "probe"; } ''
    mkdir -p $out/bin $out/libexec $out/share/applications
    cat > $out/libexec/hands <<'END'
    #!${final.runtimeShell}
    place=$HOME/.config/probe
    mkdir -p "$place"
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
    cat > $out/bin/probe <<END
    #!${final.runtimeShell}
    # What Doma has put in front stays there, such as the programs from outside of a room.
    export PATH="\$PATH:${lib.makeBinPath tools}"
    # The same protected program, inside and outside the room, without a stand-in from PATH.
    export PROBE_SSH=${final.openssh}/bin/ssh
    exec ${final.foot}/bin/foot --app-id=probe --title=Probe $out/libexec/hands
    END
    chmod +x $out/bin/probe $out/libexec/hands
    cat > $out/share/applications/probe.desktop <<END
    [Desktop Entry]
    Type=Application
    Name=Probe
    Exec=probe
    Icon=foot
    END
  '';
}
