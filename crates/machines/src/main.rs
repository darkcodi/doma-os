//! Runs the tests in `tests`, each in a build of its own: `nix build .#checks.x86_64-linux.vm-unlock`.

mod tests;

fn main() -> std::process::ExitCode {
    doma_machines::run(tests::ALL)
}
