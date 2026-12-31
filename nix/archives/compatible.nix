# Recompute the actual package of the selected source with just the replaced slots filled by
# the old programs. A change to another program, the toolkit it uses, the assets beside it,
# the boot menu or the libraries from flake.lock needs a new checked set of finished programs.
{
  lib,
  current,
  base,
  programs,
  listed,
  published,
}:
let
  names = lib.attrNames programs;
  onDisk = program: builtins.unsafeDiscardStringContext program.outPath;
  same =
    lib.all (name: base.programs ? ${name} && current.programs ? ${name}) names
    &&
      map onDisk base.finished == map onDisk (
        [ (current.withPrograms (lib.getAttrs names base.programs)) ] ++ builtins.tail current.finished
      );
  checked = program: listed ? ${onDisk program} && listed.${onDisk program} ? narHash;
in
if
  listed == null
  || listed != published
  || !lib.all checked (base.finished ++ lib.attrValues base.programs)
then
  throw "Doma's archive base is missing checked finished programs."
else if !same then
  throw "The Doma programs outside this patch have changed. Prepare a new baseline."
else
  base
