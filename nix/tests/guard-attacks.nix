# What a program tries that runs as the owner and wants to be root without a click (`crates/machines/src/tests/guard_attacks.rs`). It is a test
# of its own, so that both take less than a minute.
arguments:
import ./guard.nix arguments
// {
  name = "doma-guard-attacks";
  test = "guard-attacks";
}
