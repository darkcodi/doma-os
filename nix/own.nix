# The versions that Doma's own programs are made of: those in the flake.lock of this source.
#
# A profile has a flake.lock as well, and there nixpkgs moves on with every update of the owner's packages. The system and
# all apps come from that one. Doma's programs don't follow it, or every update would compile them again
# (docs/ARCHITECTURE.md, "Finished programs").
#
# Returns where the source of an input is in the store.
{ inputs }:
let
  lock = builtins.fromJSON (builtins.readFile (inputs.self.outPath + "/flake.lock"));
in
name:
let
  inherit (lock.nodes.${lock.nodes.${lock.root}.inputs.${name}}) locked;
in
if inputs.${name}.narHash or null == locked.narHash then
  inputs.${name}.outPath
else if locked.type == "github" then
  # `fetchTree` would ask GitHub although the source is on the disk already. This looks there first.
  fetchTarball {
    name = "source";
    url = "https://github.com/${locked.owner}/${locked.repo}/archive/${locked.rev}.tar.gz";
    sha256 = locked.narHash;
  }
else
  (builtins.fetchTree locked).outPath
