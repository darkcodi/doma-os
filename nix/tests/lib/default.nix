# What tests add to a machine: two small programs that fill a folder and look at it, and one that asks the desktop what it
# shows. All of them are `crates/inside`.
#
# `boots.rs` and `hands.rs` in `crates/machines` are their other half.
{ inside, ... }:
{
  environment.systemPackages = [ inside ];
}
