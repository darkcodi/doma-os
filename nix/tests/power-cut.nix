# The power fails at the most dangerous step of **Keep after restart** (`crates/machines/src/tests/power_cut.rs`).
{ vm, ... }:
{
  name = "doma-power-cut";
  test = "power-cut";
  nodes.machine.imports = [
    vm
    ./lib
  ];
}
