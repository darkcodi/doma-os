# A service has no interactive development shell. Test the environment it
# receives with an empty PATH, then put the installed launcher in front of it.
{
  pkgs,
  tools,
  launcher,
  shellHook,
}:
let
  hook = pkgs.lib.replaceStrings [ "/run/current-system/doma" ] [ "$PWD/desktop" ] shellHook;
  check = pkgs.writeShellScript "check-build-tools" ''
    set -eu
    export HOME="$PWD/home"
    mkdir "$HOME"
    for tool in bwrap cc cargo-clippy cargo-fmt cargo-nextest git ld.mold rustc rustdoc sccache; do
      command -v "$tool"
    done
    test -f "$LIBCLANG_PATH/libclang.so"
    test -n "$BINDGEN_EXTRA_CLANG_ARGS"
    pkg-config --exists --print-errors pixman-1 xkbcommon libinput libseat libudev libdisplay-info gbm libpipewire-0.3
    [[ "$NIX_LDFLAGS" != *"${tools}/lib"* ]]

    # On a different Linux there's only the Cargo from the development shell.
    ${hook}
    test "$(command -v cargo)" = "$DOMA_BUILD_REAL_CARGO"

    # On Doma the launcher sees a remote request, and passes local work
    # straight through to that same Cargo, even with more than one PATH entry.
    mkdir -p desktop/cargo/bin src
    ln -s ${launcher}/bin/doma-cargo desktop/cargo/bin/cargo
    ${hook}
    ${hook}
    test "$(command -v cargo)" = "$PWD/desktop/cargo/bin/cargo"
    echo -e '[package]\nname="sample"\nversion="0.1.0"\nedition="2024"' > Cargo.toml
    echo 'fn main() { println!("local"); }' > src/main.rs
    if DOMA_BUILD_REMOTE=1 cargo build --offline 2>log; then exit 1; fi
    grep -F "Add a remote build server" log
    cargo build --offline
    test "$(target/debug/sample)" = local

    # The compiler loads a macro that was linked with the other libraries, and
    # clippy reads what the compiler has written. Both have to fit together.
    mkdir -p macros/src
    echo -e '[package]\nname="macros"\nversion="0.1.0"\nedition="2024"\n[lib]\nproc-macro=true' > macros/Cargo.toml
    echo '#[proc_macro] pub fn word(_: proc_macro::TokenStream) -> proc_macro::TokenStream { "\"macro\"".parse().unwrap() }' > macros/src/lib.rs
    echo -e '[dependencies]\nmacros={path="macros"}' >> Cargo.toml
    echo 'fn main() { let word = macros::word!(); println!("{}", word); return; }' > src/main.rs
    cargo build --offline
    test "$(target/debug/sample)" = macro
    cargo clippy --offline 2>log
    grep -F clippy::needless_return log
    cargo fmt
    grep -Fx '    let word = macros::word!();' src/main.rs
  '';
in
pkgs.runCommand "doma-build-server-tools" { } ''
  env -i ${tools}/bin/doma-build-env ${check}
  touch "$out"
''
