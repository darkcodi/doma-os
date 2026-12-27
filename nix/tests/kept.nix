# Kept and temporary folders, on a disk that is small enough to be filled up (`crates/machines/src/tests/kept.rs`).
{ vm, ... }:
{
  name = "doma-kept";
  test = "kept";
  nodes.machine = {
    imports = [
      vm
      ./lib
    ];
    # Small enough to be filled up in the end.
    virtualisation.diskSize = 3072;
  };
}
