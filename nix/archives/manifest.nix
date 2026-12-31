# This comes from the selected source, never from a release asset or a URL in an entry.
{
  lib,
  names ? null,
}:
manifest:
let
  matches = pattern: text: builtins.isString text && builtins.match pattern text != null;
  hash = matches "[0-9a-f]{64}";
  revision = matches "[0-9a-f]{40}";
  size = n: builtins.isInt n && n > 0 && n <= 536870912;
  number = "(0|[1-9][0-9]*)";
  complete = names != null;
  entry =
    name: item:
    (
      complete
      || lib.elem name [
        "doma-calculator"
        "doma-mail"
      ]
    )
    && builtins.isAttrs item
    &&
      builtins.attrNames item == [
        "archive"
        "binarySha256"
        "bucket"
        "fileSize"
        "sha256"
        "unpackedSize"
      ]
    && matches "programs(-([2-9]|[1-9][0-9]+))?" item.bucket
    && hash item.sha256
    && hash item.binarySha256
    && item.archive == "${name}-${item.sha256}.tar.zst"
    && size item.fileSize
    && size item.unpackedSize;
  valid =
    builtins.isAttrs manifest
    &&
      builtins.attrNames manifest == lib.optionals (!complete) [
        "base"
        "baseNarHash"
      ]
      ++ [
        "format"
        "programs"
        "source"
        "system"
        "version"
      ]
    && builtins.isInt manifest.format
    && manifest.format == (if complete then 2 else 1)
    && manifest.system == "x86_64-linux"
    && matches "${number}[.]${number}[.]${number}" manifest.version
    && (complete || revision manifest.base)
    && revision manifest.source
    && (complete || matches "sha256-[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=" manifest.baseNarHash)
    && builtins.isAttrs manifest.programs
    && (!complete || builtins.attrNames manifest.programs == lib.sort builtins.lessThan names)
    && lib.all lib.id (lib.mapAttrsToList entry manifest.programs);
in
if valid then manifest else throw "Invalid Doma program archive manifest (nix/archives.json)."
