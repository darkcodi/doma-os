//! Which programs of this computer may open the usual things, and how long it takes to find that out: `cargo run -p doma-guard-service --example
//! programs -- FOLDER`. It only looks, and writes what is proven into the folder. The second time is what a start of the computer takes.

use doma_guard::files::{Rules, Thing};
use doma_guard_service::files::nix::Real;
use doma_guard_service::files::store::{Store, Wanted};
use std::time::Instant;

fn main() {
    let folder = std::env::args()
        .nth(1)
        .expect("a folder for what is proven");
    let owner = std::env::var("USER").unwrap_or_default();
    let store = || {
        let nix = Real {
            owner: owner.clone(),
        };
        let file = std::path::Path::new(&folder).join("proven.json");
        Store::new("/nix/store".into(), file, Box::new(nix))
    };
    let rules = Rules::default();
    let own = [
        "doma-explorer",
        "doma-portal",
        "doma-profile-service",
        "doma-room",
    ];
    let wanted = Wanted {
        programs: rules
            .protected()
            .into_iter()
            .flat_map(|id| {
                let helpers = Thing::of(id).into_iter().flat_map(|thing| thing.helpers);
                let helpers = helpers.map(|helper| (*helper).into());
                rules.programs(id).into_iter().chain(helpers)
            })
            .collect(),
        own: own
            .map(|name| (name.to_owned(), format!("bin/{name}")))
            .into(),
    };
    for (what, new) in [
        ("the programs alone", None),
        ("everything", None),
        ("what is known", Some(&[][..])),
        ("everything again", None),
    ] {
        let start = Instant::now();
        let found = match what {
            "the programs alone" => store().search_first(&wanted),
            _ => store().search(&wanted, new),
        };
        println!(
            "{what}: {:?}, {} folders with code",
            start.elapsed(),
            found.code.len()
        );
        if what == "everything" {
            for (program, files) in &found.programs {
                println!("  {program}");
                for file in files {
                    println!("    {}", file.display());
                }
            }
            for file in &found.own {
                println!("  {}", file.display());
            }
        }
    }
}
