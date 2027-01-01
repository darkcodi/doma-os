# Inspect the ELF without running it. Drop the build machine's interpreter and paths.
readelf -Whld "$file" > headers
grep -Eq 'Class:[[:space:]]+ELF64$' headers
grep -Eq 'Data:.*little endian$' headers
grep -Eq 'Machine:[[:space:]]+Advanced Micro Devices X86-64$' headers
case "$program" in *.so) loaders=0 ;; *) loaders=1 ;; esac
# A program has a loader. A library has none, and `sudo` couldn't load a program under its name.
if [ "$(grep -Fc 'Requesting program interpreter:' headers)" != "$loaders" ]; then
  echo "$program is of another kind" >&2
  exit 1
fi
if grep -Eq '\((AUDIT|DEPAUDIT|FILTER|AUXILIARY)\)|\(NEEDED\).*/' headers; then
  echo "Unexpected library reference in $program" >&2
  exit 1
fi
[ "$loaders" = 0 ] || patchelf --set-interpreter "$interpreter" "$file"
# An app can bring a glibc of its own and name it in LD_LIBRARY_PATH, as Debian packages do. Only DT_RPATH counts before that.
# With DT_RUNPATH, `doma-outside` would get the libc of the app under the loader from here, and crash before its first line.
rpath=()
[ "$program" != doma-outside ] || rpath=(--force-rpath)
patchelf "${rpath[@]}" --set-rpath "$libraries" "$file"
patchelf "${rpath[@]}" --shrink-rpath "$file"
# Runtime lookups are invisible to --shrink-rpath.
case "$program" in
  doma-compositor) patchelf --add-rpath "$graphics" "$file" ;;
  doma-check-password) patchelf --add-rpath "$pam" "$file" ;;
esac
if [ "$program" = doma-outside ] && [[ "$(readelf -Wd "$file")" != *"(RPATH)"* ]]; then
  echo "$program would load the libraries of an app" >&2
  exit 1
fi
[ "$loaders" = 0 ] || test "$(patchelf --print-interpreter "$file")" = "$interpreter"
# The chosen glibc loader checks the whole dependency tree without calling main.
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$interpreter" --inhibit-cache --list "$file"
chmod 0555 "$file"
