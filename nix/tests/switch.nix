# Installing apps on a computer that builds and switches by itself (`crates/machines/src/tests/switch.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  # Beside these, one more app has to come as quickly as if it were the only one. They bring what sets are put together from:
  # menu entries, icons, file types and settings.
  others = [
    "bat"
    "btop"
    "evince"
    "fd"
    "galculator"
    "gnome-calculator"
    "gnome-characters"
    "gnome-clocks"
    "gnome-text-editor"
    "htop"
    "jq"
    "mc"
    "ncdu"
    "nnn"
    "ripgrep"
    "ristretto"
    "tree"
    "viewnior"
    "zathura"
  ];
in
{
  name = "doma-switch";
  test = "switch";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ] ++ others;
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      inherit others;
      # Doma itself, for somebody else's profile that comes with another one.
      source = inputs.self;
    };
}
