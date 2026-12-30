//! A balloon from a program that doesn't wait for an answer.

use std::collections::HashMap;
use zbus::Variant;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub text: String,
    /// Where it leads, such as `doma:lookout/holes/ignore/RUSTSEC-2026-0740`. See the [crate](crate) for how that works.
    pub address: String,
}

/// Text in here is shown as it is. Clean what strangers have written with [`clean`] first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Balloon {
    /// One of Doma's icons, such as `warn`.
    pub picture: &'static str,
    pub title: String,
    pub text: String,
    /// Where a click beside the buttons leads.
    pub address: String,
    /// At most four fit.
    pub buttons: Vec<Button>,
}

impl Balloon {
    /// Hands it over to the program with the balloons. An error means that nobody will see it.
    pub async fn show(&self, bus: &zbus::Connection) -> Result<(), String> {
        let hints = HashMap::from([("x-doma-address", Variant::from(&*self.address))]);
        let buttons: Vec<&str> = self
            .buttons
            .iter()
            .flat_map(|button| [&*button.address, &*button.text])
            .collect();
        // The text can have markup there, and this has none.
        let text = self
            .text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let body = (
            "Doma",
            0u32,
            self.picture,
            &*self.title,
            text,
            buttons,
            hints,
            -1i32,
        );
        let call = bus.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body);
        call.await.map(drop).map_err(|e| e.to_string())
    }
}

/// Text that a stranger has written, in one line and at most `most` letters long. Nothing invisible stays, and nothing that turns
/// the words around.
pub fn clean(text: &str, most: usize) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
                | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
    };
    let plain = text.trim().chars().map(|c| match c {
        '\n' | '\t' => ' ',
        c if is_odd(c) => '?',
        c => c,
    });
    let mut clean: String = plain.clone().take(most).collect();
    if plain.count() > most {
        clean.pop();
        clean.truncate(clean.trim_end().len());
        clean.push('…');
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_strangers_are_short_and_plain() {
        assert_eq!(
            clean("a crate\nwith\ttwo lines", 80),
            "a crate with two lines"
        );
        assert_eq!(clean("shop\u{202e}gnp.exe\u{7}", 80), "shop?gnp.exe?");
        assert_eq!(clean("tag\u{e0041}", 80), "tag?");
        assert_eq!(clean("0123456789", 10), "0123456789");
        assert_eq!(clean("01234567 90", 10), "01234567…");
        assert_eq!(clean(&"é".repeat(100_000), 80).chars().count(), 80);
    }

    type Asked = (String, String, String, Vec<String>, String, i32);

    /// Stands in for the program with the balloons, and keeps what it was asked to show.
    struct Pretended(std::sync::mpsc::Sender<Asked>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Pretended {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: String,
            _replaces: u32,
            icon: String,
            title: String,
            text: String,
            buttons: Vec<String>,
            hints: HashMap<String, zbus::OwnedVariant>,
            time: i32,
        ) -> u32 {
            let address = match hints.get("x-doma-address").map(|value| &**value) {
                Some(Variant::Str(address)) => address.to_string(),
                _ => String::new(),
            };
            let _ = self.0.send((icon, title, text, buttons, address, time));
            7
        }
    }

    #[test]
    fn a_balloon_arrives_whole_and_without_markup() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (tell, asked) = std::sync::mpsc::channel();
        let balloon = Balloon {
            picture: "shield-warning",
            title: "A package you use has a known hole".into(),
            text: "zbus in <b>a&b</b>".into(),
            address: "doma:known-holes/".into(),
            buttons: vec![Button {
                text: "Show".into(),
                address: "doma:known-holes/a".into(),
            }],
        };
        let shown = runtime.block_on(async {
            let (here, there) = std::os::unix::net::UnixStream::pair().unwrap();
            let server = zbus::connection::Builder::unix_stream(there)
                .server(zbus::Guid::generate())
                .p2p()
                .serve_at(PATH, Pretended(tell))
                .build();
            let client = zbus::connection::Builder::unix_stream(here).p2p().build();
            let (server, client) = tokio::join!(server, client);
            let _server = server.unwrap();
            balloon.show(&client.unwrap()).await
        });
        assert_eq!(shown, Ok(()));
        let text = "zbus in &lt;b&gt;a&amp;b&lt;/b&gt;";
        assert_eq!(
            asked.recv().unwrap(),
            (
                "shield-warning".into(),
                balloon.title,
                text.into(),
                vec!["doma:known-holes/a".into(), "Show".into()],
                "doma:known-holes/".into(),
                -1
            )
        );
    }
}
