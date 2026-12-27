//! Prints every device of this computer, with its driver and what is wrong: `cargo run -p doma-hardware --example devices`.

use doma_hardware::Files;
use doma_hardware::devices::{Beside, Devices, kernel_log};

fn main() {
    let start = std::time::Instant::now();
    let log = kernel_log();
    println!("The kernel's messages took {:?}", start.elapsed());
    let beside = Beside {
        log,
        ..Beside::default()
    };
    let start = std::time::Instant::now();
    let found = Devices::read(&Files::here(), &beside);
    let took = start.elapsed();
    println!("{:#?}", found.computer);
    for device in &found.all {
        let driver = device.driver.as_ref().map(|driver| driver.name.as_str());
        let driver = driver.unwrap_or("-");
        println!(
            "{:?}: {} [{driver}] {:?} {:?}, {} in {:?}",
            device.group, device.name, device.state, device.place, device.id, device.above
        );
    }
    let lines = beside.log.map(|log| log.lines().count());
    println!("Messages of the kernel: {lines:?}. {took:?}");
}
