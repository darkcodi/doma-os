//! `doma-addon-signing`: has Mozilla sign the add-on of Doma Keys, and puts it where a system takes it from (`nix/modules/firefox.nix`).
//!
//! ```sh
//! doma-addon-signing pack /tmp/keys.xpi                 # Only packs it, for the first upload by hand and for a look at it
//! doma keys run -- doma-addon-signing sign              # Uploads it, waits, and puts the signed file into services/keys-firefox/signed
//! ```
//!
//! **Only the owner does this,** because it takes their account at addons.mozilla.org. The two values of its key are in Doma Keys, as a project
//! in this folder with `WEB_EXT_API_KEY` and `WEB_EXT_API_SECRET`. Those are the names that Mozilla's own tool has for them.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use doma_addon_signing::{Channel, Key, Mozilla, SERVER, Waits, pack, sign};
use doma_keys::Secret;
use std::path::PathBuf;
use std::time::Duration;

/// Has Mozilla sign the add-on of Doma Keys.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// The folder of the add-on
    #[arg(long, default_value = "services/keys-firefox/addon")]
    from: PathBuf,
    /// `enterprise`: only a policy can install it, and Mozilla has fewer rules for it. `unlisted`: everybody who has the file
    #[arg(long, value_enum, default_value = "enterprise")]
    channel: Channel,
    #[command(subcommand)]
    what: What,
}

#[derive(Subcommand)]
enum What {
    /// Only packs it. The same files always make the same archive
    Pack { to: PathBuf },
    /// Uploads it, waits until Mozilla has signed it, and keeps the result
    Sign {
        /// Where the signed file goes, with its version and checksum beside it
        #[arg(long, default_value = "services/keys-firefox/signed")]
        to: PathBuf,
        /// Another server than Mozilla's, for a trial
        #[arg(long, default_value = SERVER)]
        server: String,
        /// Gives up after so many minutes. The upload stays, and the next start goes on with it
        #[arg(long, default_value_t = 60)]
        minutes: u64,
    },
}

fn main() -> Result<()> {
    let options = Options::parse();
    let packed = pack(&options.from, options.channel)?;
    match options.what {
        What::Pack { to } => {
            std::fs::write(&to, &packed.file).with_context(|| to.display().to_string())?;
            println!("{} has version {}.", to.display(), packed.version);
        }
        What::Sign {
            to,
            server,
            minutes,
        } => {
            let named = |name: &str| {
                let value = std::env::var(name).ok().filter(|value| !value.is_empty());
                value
                    .with_context(|| format!("{name} is missing. Start this with `doma keys run`."))
            };
            let key = Key {
                issuer: named("WEB_EXT_API_KEY")?,
                secret: Secret::new(named("WEB_EXT_API_SECRET")?),
            };
            let waits = Waits {
                between: Duration::from_secs(10),
                at_most: Duration::from_secs(minutes * 60),
            };
            let signed = sign(
                &Mozilla::new(&server, key),
                &packed,
                options.channel,
                &to,
                waits,
            )?;
            println!(
                "Mozilla has signed version {}. {} has it. Commit both files there.",
                signed.version,
                to.display()
            );
        }
    }
    Ok(())
}
