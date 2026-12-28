# What the unit of `nix/modules/store.nix` does after a power cut, with the real Nix and a made-up store. `vm-apps` has it in a
# whole system.
{ pkgs, unit }:
pkgs.runCommand "doma-whole-store" { nativeBuildInputs = [ pkgs.util-linux ]; } ''
  look="${unit.serviceConfig.ExecStart}" note="${unit.serviceConfig.ExecStop}"
  export PATH=${unit.environment.PATH}:$PATH
  export NIX_STORE_DIR=$PWD/store NIX_STATE_DIR=$PWD/state NIX_LOG_DIR=$PWD/log HOME=$PWD
  export NIX_REMOTE=${unit.environment.NIX_REMOTE}
  export NIX_CONFIG="${unit.environment.NIX_CONFIG}
  build-users-group ="
  mkdir store state

  put() { # a name, and the paths that it leads to. Says the path
    local name=$1 path
    shift
    path=$NIX_STORE_DIR/$(sha256sum <<< "$name" | tr -d e | cut -c 1-32)-$name
    mkdir "$path"
    echo "$name" "$@" > "$path/file"
    printf '%s\n' "$path" "" $# "$@" | nix-store --register-validity
    echo "$path"
  }
  empty() { chmod u+w "$1/file" && : > "$1/file"; }
  remove() { chmod -R u+w "$1" && rm -r "$1"; }
  change() { sqlite3 state/db/db.sqlite "update ValidPaths set $2 where path = '$1'"; }
  number() { sqlite3 state/db/db.sqlite "select id from ValidPaths where path = '$1'"; }
  start() { timeout ${toString unit.serviceConfig.TimeoutStartSec} $look; }
  there() {
    for path in "$@"; do [ -e "$path" ] && nix-store --check-validity "$path" || { echo "$path is gone"; exit 1; }; done
  }
  gone() {
    for path in "$@"; do
      if [ -e "$path" ] || nix-store --check-validity "$path" 2> /dev/null; then echo "$path is there"; exit 1; fi
    done
  }

  old=$(put old)
  start

  echo "What the computer runs with stays, and everything else that is broken goes."
  manual=$(put manual)
  software=$(put system-path $manual)
  system=$(put system $software)
  library=$(put library)
  krita=$(put krita $library)
  now=$(put apps-now $library)
  next=$(put apps-next $krita)
  tried=$(put tried $krita)
  apps=state/profiles/per-user/amber
  mkdir -p $apps/doma .local/state/doma
  ln -s $system state/profiles/system-1-link
  ln -s $now $apps/profile
  ln -s $now $apps/doma/now
  ln -s $next $apps/doma/next
  nix-store --add-root $PWD/.local/state/doma/tried-update --realise $tried
  empty $old
  empty $manual
  remove $krita
  start
  there $manual $software $system $library $now
  gone $krita $next $tried
  [ "$(ls $apps/doma)" = now ]
  # It was on the disk long ago, so nobody has looked.
  there $old

  echo "Thousands of lost plans take no process each."
  nix-instantiate --eval --read-write-mode --strict --expr 'map (number: (derivation {
    name = "plan-''${toString number}";
    system = "none";
    builder = "none";
  }).drvPath) (builtins.genList (number: number) 5000)' > /dev/null
  find store -name '*-plan-*.drv' -delete
  start
  [ "$(sqlite3 state/db/db.sqlite "select count(*) from ValidPaths where path like '%-plan-%'")" = 0 ]
  there $system $now

  echo "It doesn't matter what the clock said, or what came later."
  ahead=$(put ahead)
  change $ahead "registrationTime = registrationTime + 7200"
  krita=$(put krita $library)
  empty $krita
  later=$(put later)
  change $later "registrationTime = registrationTime + 86400"
  start
  gone $krita
  there $ahead $later

  echo "If the time is up, the next start goes on from there."
  large=$(put large)
  change $large "narSize = 3000000000"
  krita=$(put krita $library)
  empty $krita
  mkdir cut-off
  cat > cut-off/nix << END
  #!$SHELL
  paths=\$(cat)
  # Like systemd, it ends the script and everything that it has started.
  case \$paths in *-krita*) kill 0 ;; esac
  exec $(type -P nix) "\$@" <<< "\$paths"
  END
  chmod +x cut-off/nix
  if PATH=$PWD/cut-off:$PATH setsid --wait $look; then exit 1; fi
  [ "$(cat state/doma-whole)" = "$(number $large)" ]
  there $krita
  start
  gone $krita

  echo "After a shutdown, there is nothing to look at."
  last=$(put last)
  $note
  empty $last
  start
  there $last
  touch $out
''
