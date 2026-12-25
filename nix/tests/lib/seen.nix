# Doma's programs with one difference: the desktop tells a test what is on it, on real displays and before anyone has signed
# in as well. The owner's desktop never does that (`compositor/src/screen/mod.rs`, "Who may connect").
#
# Only the program that starts the compositor is another one. It opens a socket and hands it over. `hands.py` is the other
# half, and only asks. Every click and every letter of a test comes from the mouse and the keyboard of the machine.
{ pkgs, doma }:
let
  compositor = pkgs.writeScript "doma-compositor" ''
    #!${pkgs.python3Minimal}/bin/python3 -I
    import os, socket, sys
    path = os.environ["XDG_RUNTIME_DIR"] + "/doma-seen.sock"
    if os.path.exists(path):
        os.unlink(path)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(path)
    listener.listen()
    listener.setblocking(False)
    os.set_inheritable(listener.fileno(), True)
    itself = os.path.join(os.path.dirname(os.path.realpath(__file__)), "doma-compositor-itself")
    os.execv(itself, [*sys.argv, "--allow-screen", "--screen-fd", str(listener.fileno())])
  '';
in
pkgs.runCommand "doma-seen" { } ''
  cp -r --no-preserve=ownership ${doma} $out
  chmod -R u+w $out
  # A session is one folder with everything in it, so nothing may lead back to the other one.
  grep -rlZ --fixed-strings ${doma} $out/share | xargs -0r sed -i "s|${doma}|$out|g"
  mv $out/bin/doma-compositor $out/bin/doma-compositor-itself
  cp ${compositor} $out/bin/doma-compositor
''
