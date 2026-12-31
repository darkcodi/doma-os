# Whether `nix/programs.json` names the finished programs of this source. It compares names and builds nothing, so it is
# quick. Between two commits the answer is mostly no. It only counts before a push of main, when `nix/programs.sh --check`
# also asks whether they are on GitHub.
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
      echo "Before you push main: tests/queue.sh nix/programs.sh /tmp/programs"
      exit 1
    fi
    touch $out
  ''
