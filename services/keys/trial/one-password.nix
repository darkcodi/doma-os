# The same machine with the part between Doma Keys and 1Password, in its real unit and with the real `op`, but without any way to the internet. What
# happens is in `one-password.sh`.
#
#   services/keys/trial/try.sh PROGRAMS WORK 600 one-password.nix
#
# PROGRAMS/bin also needs doma-keys-1password and the example `try_op` of that crate (`--features fake`), and WORK/out the folder `op` that
# `try_op fetch` has made.
{ programs }:
import ./machine.nix {
  inherit programs;
  steps = ./one-password.sh;
  more = [
    ../../../nix/modules/doma-keys-1password.nix
    { virtualisation.restrictNetwork = true; }
  ];
}
