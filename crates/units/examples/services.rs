//! Prints the services of this computer once, as Services sees them. It only reads: `cargo run -p doma-units --example services`

use doma_units::{memory, systemd, table};

#[tokio::main(flavor = "current_thread")]
async fn main() -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    let begin = std::time::Instant::now();
    systemd::follow(&bus, |services| {
        for one in services.iter().flatten() {
            let name = table::find(&one.unit, false).map_or("", |known| &known.name);
            let needs = table::needs(&one.unit, false);
            let memory = one
                .group
                .as_ref()
                .and_then(|group| memory::of(&memory::groups(), group));
            let megabytes = memory.map_or(0, |bytes| bytes >> 20);
            println!(
                "{}\t{name}\t{needs:?}\t{:?}\t{:?}\t{megabytes} MB\t{}",
                one.unit, one.state, one.starts, one.about
            );
        }
        eprintln!("{:?}", begin.elapsed());
        false
    })
    .await
}
