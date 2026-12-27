//! What this computer says about itself: `cargo run -p doma-hardware --example look`

fn main() {
    println!("{:#?}", doma_hardware::Machine::look());
}
