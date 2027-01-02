//! The Linux programs of the system and its build-time generators. Keep this
//! list independent of the source a Folder client sends. The archive tool
//! shares it, and Nix checks the set against the actual workspace manifests.
pub const PROGRAMS: &[&str] = &[
    "cargo-credential-doma",
    "docker-credential-doma",
    "doma",
    "doma-about",
    "doma-activation-helper",
    "doma-app-proxy",
    "doma-app-wizard",
    "doma-ask",
    "doma-aws-key",
    "doma-build-server",
    "doma-build-worker",
    "doma-builds",
    "doma-calculator",
    "doma-cargo",
    "doma-catalog",
    "doma-changes",
    "doma-check-password",
    "doma-claude-policy",
    "doma-compositor",
    "doma-confirm",
    "doma-devices",
    "doma-downloads",
    "doma-events",
    "doma-explorer",
    "doma-firefox-look",
    "doma-firefox-reader",
    "doma-folder-helper",
    "doma-greeter",
    "doma-guard-service",
    "doma-history",
    "doma-installer",
    "doma-key-look",
    "doma-key-move",
    "doma-key-reader",
    "doma-keys",
    "doma-keys-1password",
    "doma-keys-desk",
    "doma-keys-firefox",
    "doma-keys-github",
    "doma-keys-link",
    "doma-keys-service",
    "doma-keys-sign-in",
    "doma-known-holes",
    "doma-lock",
    "doma-lookout",
    "doma-loose-keys",
    "doma-mail",
    "doma-minesweeper",
    "doma-notepad",
    "doma-notifications",
    "doma-outside",
    "doma-paint",
    "doma-permission-service",
    "doma-picture-reader",
    "doma-pointers",
    "doma-portal",
    "doma-print",
    "doma-printers",
    "doma-profile-service",
    "doma-project",
    "doma-push-check",
    "doma-question",
    "doma-radio-keeper",
    "doma-room",
    "doma-room-bring",
    "doma-script-shell",
    "doma-search",
    "doma-services",
    "doma-session-manager",
    "doma-settings",
    "doma-snipping",
    "doma-software",
    "doma-solitaire",
    "doma-splash",
    "doma-start-words",
    "doma-starts",
    "doma-taskbar",
    "doma-tasks",
    "doma-terminal",
    "doma-tunes",
    "doma-updates",
    "doma-viewer",
    "doma-vm",
    "doma-vm-init",
    "doma-watcher",
    "doma-welcome",
    "git-credential-doma",
    "libdoma_sudo_gate.so",
];

/// The one that is no program: `sudo` loads it into itself (`crates/sudo-gate`). It has no loader and nowhere to begin.
pub const LIBRARY: &str = "libdoma_sudo_gate.so";

/// Whether an entry of `nix/archives.json` can have this name: a plain file name in small letters. Docker, Git and `sudo` choose how some of
/// them begin, and the list of another version can have names that this one doesn't know. The archive tool and Doma Update share this rule.
/// Which names a version really needs is up to `PROGRAMS` there.
#[allow(dead_code)] // The build server has no use for it.
pub fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.'))
}

// The ordinary development profile keeps the project's compiler choices
// and the warm incremental directory. Remove symbols on the build machine,
// before the executables cross the network.
pub const PROFILE: &[(&str, &str)] = &[
    ("CARGO_PROFILE_DEV_LTO", "off"),
    ("CARGO_PROFILE_DEV_DEBUG", "false"),
    // In particular, leave out the virtual screen password checker.
    ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
    ("CARGO_PROFILE_DEV_PANIC", "abort"),
    ("CARGO_PROFILE_DEV_STRIP", "symbols"),
];

/// A successful Cranelift build can still abort on an unsupported SIMD
/// instruction. These are the crates that emitted the traps, including
/// inlined and generic code from dependencies. In particular, the profile
/// service hit an AVX2 shift during its first request on a virtual screen.
/// Apply the exceptions to every shipped build, including app-only patches.
pub fn build_arguments() -> Vec<String> {
    let mut args: Vec<_> = [
        "age",
        "argon2",
        "blake2",
        "doma-archives",
        "filtra_kernels",
        "half",
        "hpke",
        "image",
        "jxl-color",
        "jxl-grid",
        "jxl-modular",
        "jxl-render",
        "keccak",
        "ml-kem",
        "moxcms",
        "oo7",
        "poly1305",
        "resvg",
        "salsa20",
        "scrypt",
        "sha2",
        "sha3",
        "shake",
        "tiny-skia",
        "x-wing",
        "zip",
        "zune-jpeg",
    ]
    .map(|name| format!("--doma-package-backend={name}=llvm"))
    .into();
    args.extend(["build".into(), "--locked".into()]);
    args
}

/// No program of the system needs these packages: stand-ins, tests in virtual machines, the menu before the start, which is built for the
/// firmware, and what only a developer starts. **They have to stay out,** because Cargo gives each program the features that all packages of
/// the same build want together, and stand-ins want what only a test may have. `nix/package.nix` reads this list, too.
pub const LEFT_OUT: &[&str] = &[
    "doma-addon-signing",
    "doma-boot-menu",
    "doma-fakes",
    "doma-inside",
    "doma-login-service",
    "doma-machines",
    "doma-preview",
    "doma-small-vm",
    "doma-toolkit-tests",
];

/// The features that a package of Doma can have in a finished program. Every other one is for tests, and no program is packed with it.
#[allow(dead_code)] // The build server has no use for it.
pub const FEATURES: &[&str] = &[
    "bus", "cases", "default", "heic", "make", "manager", "shell", "updates",
];

pub fn arguments() -> Vec<String> {
    let mut args = build_arguments();
    args.push("--workspace".into());
    args.extend(LEFT_OUT.iter().map(|name| format!("--exclude={name}")));
    // Cargo can't name one library, so it makes those of all packages. The programs need nearly all of them anyway.
    args.push("--lib".into());
    let programs = PROGRAMS.iter().filter(|name| **name != LIBRARY);
    args.extend(programs.map(|name| format!("--bin={name}")));
    args
}

// Cargo can finish successfully despite this Cranelift diagnostic.
pub fn compiler_trap(line: &[u8]) -> bool {
    String::from_utf8_lossy(line).contains("replacing with trap")
}

pub const TRAP_ERROR: &str = "The compiler replaced an instruction with a trap. See the build log and use LLVM for the affected package.";
