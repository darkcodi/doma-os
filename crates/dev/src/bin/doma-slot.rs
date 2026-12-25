//! Waits until there is room for one more compiler, linker or VM on this computer, and then turns into it.

fn main() {
    let error = doma_dev::slot_program(std::env::args_os().skip(1));
    eprintln!("doma-slot: {error}");
    // What a shell answers when it can't start a program.
    std::process::exit(127);
}
