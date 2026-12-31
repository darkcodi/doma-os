# The same computer as in `boot-fallback.nix`, with a menu that hangs (`crates/machines/src/tests/boot_hang.rs`).
args:
import ./boot-fallback.nix args
// {
  name = "doma-boot-hang";
  test = "boot-hang";
}
