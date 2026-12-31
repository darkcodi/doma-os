# Kept and temporary folders, and what the system itself keeps, over one restart (`crates/machines/src/tests/kept.rs`).
{ vm, ... }:
{
  name = "doma-kept";
  test = "kept";
  nodes.machine.imports = [
    vm
    ./lib
  ];
}
