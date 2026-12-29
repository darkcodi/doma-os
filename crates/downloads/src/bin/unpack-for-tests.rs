//! What a program does with [`doma_downloads::HELPER`], for the tests of this crate. It is in no system.

fn main() -> std::process::ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    assert!(
        arguments
            .next()
            .is_some_and(|first| first == doma_downloads::HELPER)
    );
    doma_downloads::help(arguments)
}
