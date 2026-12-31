//! The Linux programs of the system and its build-time generators. Keep this
//! list independent of the source a Folder client sends. The archive tool
//! shares it, and Nix checks the set against the actual workspace manifests.
pub const PROGRAMS: &[&str] = &[
    "doma",
    "doma-about",
    "doma-activation-helper",
    "doma-app-proxy",
    "doma-ask",
    "doma-build-server",
    "doma-build-worker",
    "doma-builds",
    "doma-calculator",
    "doma-cargo",
    "doma-catalog",
    "doma-changes",
    "doma-check-password",
    "doma-compositor",
    "doma-confirm",
    "doma-devices",
    "doma-downloads",
    "doma-events",
    "doma-explorer",
    "doma-firefox-look",
    "doma-folder-helper",
    "doma-greeter",
    "doma-history",
    "doma-installer",
    "doma-lock",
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
    "doma-radio-keeper",
    "doma-room",
    "doma-room-bring",
    "doma-search",
    "doma-services",
    "doma-session-manager",
    "doma-settings",
    "doma-snipping",
    "doma-software",
    "doma-solitaire",
    "doma-splash",
    "doma-start-words",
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
];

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
        "doma-archives",
        "filtra_kernels",
        "half",
        "hpke",
        "image",
        "jxl-color",
        "jxl-modular",
        "ml-kem",
        "moxcms",
        "oo7",
        "poly1305",
        "resvg",
        "sha3",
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

pub fn arguments(include_try: bool) -> Vec<String> {
    let mut args = build_arguments();
    args.push("--workspace".into());
    args.extend(PROGRAMS.iter().map(|name| format!("--bin={name}")));
    if include_try {
        args.push("--bin=doma-try".into());
    }
    args
}

// Cargo can finish successfully despite this Cranelift diagnostic.
pub fn compiler_trap(line: &[u8]) -> bool {
    String::from_utf8_lossy(line).contains("replacing with trap")
}

pub const TRAP_ERROR: &str = "The compiler replaced an instruction with a trap. See the build log and use LLVM for the affected package.";
