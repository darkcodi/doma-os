# Check every entry in the pinned set. The push hook also checks source history
# and every file on GitHub. Older sources still have the Nix package list.
{
  pkgs,
  finished,
  artifacts,
  # What the file says about this platform. `null` if it offers nothing.
  listed,
}:
let
  inherit (pkgs) lib;
  paths = map (program: builtins.unsafeDiscardStringContext program.outPath) finished;
  missing = lib.optionals (listed != null) (lib.filter (path: !listed ? ${path}) paths);
in
if artifacts != null then
  # Evaluating the complete inventory checks every required entry before we
  # accept it. Publication separately verifies Git history and GitHub's copies.
  assert builtins.deepSeq artifacts.downloads (artifacts.downloads != [ ]);
  pkgs.runCommandLocal "doma-finished-programs" { } "touch $out"
else
  pkgs.runCommand "doma-finished-programs" { inherit missing; } ''
    if [ -n "$missing" ]; then
      echo "nix/programs.json doesn't name these programs of this source:"
      printf '  %s\n' $missing
      echo "Prepare nix/archives.json with prepare-programs --all before pushing main."
      exit 1
    fi
    touch $out
  ''
