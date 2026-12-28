//! `doma-print`: reads on its standard input what an app wants to have printed, and shows the print window.

use doma_print::{app::Print, work::Desk};
use doma_printing::window;
use std::process::ExitCode;

fn main() -> ExitCode {
    let ask = match window::read(std::io::stdin().lock()) {
        Ok(ask) => ask,
        Err(why) => {
            eprintln!("doma-print is opened by the menu File of an app. {why}");
            return ExitCode::from(2);
        }
    };
    doma_toolkit::run(doma_print::app::APP, move |_, cx| {
        Print::new(ask.clone(), Desk::here(), cx)
    })
}
