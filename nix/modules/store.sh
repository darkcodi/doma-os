# doma-whole-store look | note
#
# Looks for files that a power cut has taken from the Nix store. `store.nix` says why there can be some.
#
# Nix numbers whatever it registers, and no number comes twice. The mark has one of them: everything up to it is on the disk,
# and whatever came later is looked at. So it doesn't matter what the clock said, or whether a version of Doma without this
# has run since. The mark moves on with each portion, and the next start goes on from there if this one runs out of time.
set -euo pipefail

store=${NIX_STORE_DIR:-/nix/store}
state=${NIX_STATE_DIR:-/nix/var/nix}
mark=$state/doma-whole
a_path="$store/[0-9a-z]{32}-[0-9a-zA-Z+._?=-]+"
# Links of Doma that only keep something so that it needn't be made again: sets of apps, systems that nobody has activated yet
# and new versions that were tried.
only_kept="^\"?($state/profiles/per-user/[^/]+|/var/lib|.*/\.local/state)/doma/"

ask() {
  sqlite3 -cmd '.timeout 60000' "$state/db/db.sqlite" "$1"
}

newest() {
  ask 'select ifnull(max(id), 0) from ValidPaths'
}

# Everything up to this number is there. Whatever isn't on the disk yet gets there first.
move_mark() {
  sync --file-system "$store" "$state"
  echo "$1" > "$mark.new"
  sync "$mark.new"
  mv "$mark.new" "$mark"
  sync "$state"
}

# Which of these paths are broken. One process looks at all of them.
broken_of() {
  { nix store verify --no-trust --stdin <<< "$1" 2>&1 || true; } | { grep --invert-match '^checking ' || true; } |
    { grep --only-matching --extended-regexp "$a_path" || true; } | sort --unique |
    comm -12 - <(sort --unique <<< "$1")
}

# Takes broken paths away, with everything that leads to them: that is just as new, and of no use without them. But what the
# computer runs with, can start or has as its apps stays, because it may well work without that one file.
let_go() {
  local roots needed gone stay link
  roots=$(nix-store --gc --print-roots)
  # If nothing is needed, something is wrong, and it ends here.
  needed=$(grep --invert-match --extended-regexp "$only_kept" <<< "$roots" |
    grep --only-matching --extended-regexp "$a_path" | sort --unique |
    nix-store --stdin --query --requisites | sort --unique)
  gone=$(nix-store --stdin --query --referrers-closure <<< "$1" | sort --unique | comm -23 - <(echo "$needed"))
  stay=$(comm -12 <(echo "$1") <(echo "$needed"))
  if [ -n "$stay" ]; then
    echo "These are broken, but the computer needs them, so they stay:"
    head --lines=20 <<< "$stay"
  fi
  [ -n "$gone" ] || return 0
  for link in "$state"/profiles/per-user/*/doma/*; do
    if [ -L "$link" ] && grep --quiet --line-regexp --fixed-strings "$(readlink "$link")" <<< "$gone"; then
      rm "$link"
    fi
  done
  # All at once, because Nix keeps a path as long as another one leads to it.
  nix-store --stdin --delete --ignore-liveness <<< "$gone" 2>&1 | tail --lines=1 || echo "They couldn't be deleted."
}

case $1 in
  look)
    whole=$(cat "$mark" 2> /dev/null || true)
    # Without a mark, this is the first time, and nobody knows what is new.
    while [[ $whole =~ ^[1-9][0-9]*$ ]]; do
      # Each portion has 2 GB, or one path that is larger. A slow disk reads that in a quarter of a minute.
      last=$(ask "select max(id) from (select id, sum(ifnull(narSize, 0)) over (order by id) - ifnull(narSize, 0) as before
        from ValidPaths where id > $whole) where before < 2000000000")
      [ -n "$last" ] || break
      broken=$(broken_of "$(ask "select path from ValidPaths where id > $whole and id <= $last")")
      # Once more, in case the disk only stumbled.
      [ -z "$broken" ] || broken=$(broken_of "$broken")
      if [ -n "$broken" ]; then
        echo "$(wc --lines <<< "$broken") broken paths, such as:"
        head --lines=20 <<< "$broken"
        let_go "$broken"
      fi
      move_mark "$last"
      whole=$last
    done
    last=$(newest)
    [ "$last" = "$whole" ] || move_mark "$last"
    ;;
  note)
    last=$(newest)
    move_mark "$last"
    ;;
esac
