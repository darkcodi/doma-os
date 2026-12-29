//! Brings parts of the Nix store into a room that runs already: `doma-room-bring PID PATH...`. See `doma_room::outside::bring`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let pid = arguments.next().and_then(|pid| pid.to_str()?.parse().ok());
    let Some(pid) = pid else {
        eprintln!("It needs the number of a process and paths in the store.");
        return ExitCode::FAILURE;
    };
    let paths: Vec<_> = arguments.map(Into::into).collect();
    match doma_room::outside::bring::into_room_of(pid, &paths) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
