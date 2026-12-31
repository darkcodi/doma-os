# Doma Keys on two computers (`crates/machines/src/tests/keys_computers.rs`), with the Git host and the computers of `story.nix`. The entries go
# over a real `sshd`, sealed, and the 24 words open them on the other side.
arguments:
import ./story.nix arguments
// {
  name = "doma-keys-computers";
  test = "keys-computers";
}
