# Inspect the ELF without running it. Drop the build machine's interpreter and paths.
readelf -Whld "$file" > headers
grep -Eq 'Class:[[:space:]]+ELF64$' headers
grep -Eq 'Data:.*little endian$' headers
grep -Eq 'Machine:[[:space:]]+Advanced Micro Devices X86-64$' headers
grep -Fq 'Requesting program interpreter:' headers
if grep -Eq '\((AUDIT|DEPAUDIT|FILTER|AUXILIARY)\)|\(NEEDED\).*/' headers; then
  echo "Unexpected library reference in $program" >&2
  exit 1
fi
patchelf --set-interpreter "$interpreter" --set-rpath "$libraries" "$file"
patchelf --shrink-rpath "$file"
# Runtime lookups are invisible to --shrink-rpath.
case "$program" in
  doma-compositor) patchelf --add-rpath "$graphics" "$file" ;;
  doma-check-password) patchelf --add-rpath "$pam" "$file" ;;
esac
test "$(patchelf --print-interpreter "$file")" = "$interpreter"
# The chosen glibc loader checks the whole dependency tree without calling main.
env -u LD_LIBRARY_PATH -u LD_PRELOAD "$interpreter" --inhibit-cache --list "$file"
chmod 0555 "$file"
