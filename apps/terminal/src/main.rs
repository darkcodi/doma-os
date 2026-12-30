//! Terminal: a shell in a window.

use std::process::ExitCode;

fn main() -> ExitCode {
    let order = match doma_terminal::order(std::env::args().skip(1)) {
        Ok(order) => order.or_in(std::env::current_dir()),
        Err(problem) => {
            eprintln!("Terminal: {problem}");
            return ExitCode::from(2);
        }
    };
    doma_toolkit::run(doma_terminal::APP, |_, cx| {
        doma_terminal::Terminal::new(order, doma_terminal::desktop(), cx)
    })
}
