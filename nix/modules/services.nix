# `[service-start]` of the profile: how the services of systemd start that somebody wants in another way than they come.
{ config, lib, ... }:
let
  wanted = config.doma.setup.service-start or { };
  table = builtins.fromTOML (builtins.readFile ../../crates/units/services.toml);

  # What the computer can't start or be repaired without (`crates/units/src/table.rs` reads it in the same way).
  known = lib.findFirst (service: !(service.session or false)) { };
  isBase =
    name:
    let
      own = known (lib.filter (service: service.unit == name) table.service);
      fits =
        pattern:
        if lib.hasSuffix "*" pattern then
          lib.hasPrefix (lib.removeSuffix "*" pattern) name
        else
          name == pattern;
    in
    if own != { } then (own.needs or "") == "base" else lib.any fits table.rest.base;

  how =
    name:
    let
      odd = why: throw "service-start: ${builtins.toJSON name} ${why}";
    in
    # Doma has checked it. But it becomes the name of a file.
    if builtins.match "[A-Za-z0-9_][A-Za-z0-9:_.@\\-]*" name == null then
      odd "can't be the name of a service."
    else if isBase name then
      odd "is needed to start or to repair this computer, so it always starts as it comes."
    else
      wanted.${name};
  named = way: lib.filter (name: how name == way) (lib.attrNames wanted);
  each = way: value: lib.genAttrs (named way) (_: value);
  # systemd takes a unit that leads nowhere for one that never starts, whoever asks for it.
  never = each "never" { enable = lib.mkForce false; };
in
{
  systemd.services = lib.mkMerge [
    never
    (each "when-needed" { wantedBy = lib.mkForce [ ]; })
    (each "by-itself" { wantedBy = [ "multi-user.target" ]; })
  ];
  # They would start it, and only complain that they can't.
  systemd.sockets = never;
  systemd.timers = never;
  systemd.paths = never;
}
