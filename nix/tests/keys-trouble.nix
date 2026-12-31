# Doma Keys hangs, is missing or has lost its files, and somebody still signs in (`crates/machines/src/tests/keys_trouble.rs`). It is a test of
# its own, so that both take less than a minute.
arguments:
import ./keys.nix arguments
// {
  name = "doma-keys-trouble";
  test = "keys-trouble";
}
