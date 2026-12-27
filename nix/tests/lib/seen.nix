# Doma's programs with one difference: the desktop tells a test what is on it, on real displays and before anyone has signed
# in as well. The owner's desktop never does that (`compositor/src/screen/mod.rs`, "Who may connect").
#
# Only the program that starts the compositor is another one (`crates/inside`). It opens a socket and hands it over. `hands.rs`
# is the other half, and only asks. Every click and every letter of a test comes from the mouse and the keyboard of the
# machine.
{ pkgs, doma }:
pkgs.runCommand "doma-seen" { } ''
  cp -r --no-preserve=ownership ${doma} $out
  chmod -R u+w $out
  # A session is one folder with everything in it, so nothing may lead back to the other one.
  grep -rlZ --fixed-strings ${doma} $out/share | xargs -0r sed -i "s|${doma}|$out|g"
  mv $out/bin/doma-compositor $out/bin/doma-compositor-itself
  # It looks for the other one beside itself, so this can't be a link.
  cp ${doma.inside}/bin/doma-inside $out/bin/doma-compositor
''
