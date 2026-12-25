//! Share as a person sees it: clicks and keys through the real layout, against a service that answers when told.

use doma_share::app::{APP, ShareApp};
use doma_share::ask::Ask;
use doma_share::fake::{Fake, StandIn};
use doma_share::link::{Back, Link};
use doma_toolkit::Harness;

fn open(fake: Fake) -> (Harness<ShareApp>, StandIn) {
    let stand_in = StandIn::new(fake);
    let service = stand_in.clone();
    let mut app = Harness::new(APP, move |start, cx| {
        let link = Link::to_a_stand_in(service.clone(), |back: Back| back);
        ShareApp::with(link, start, cx)
    });
    app.wait();
    (app, stand_in)
}

/// Pictures for the eye, if somebody asks for them: `DOMA_PICTURES=folder`.
fn picture(app: &mut Harness<ShareApp>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = std::path::Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(path).unwrap();
    }
}

#[test]
fn it_looks_like_the_design() {
    let (mut app, _) = open(Fake::default());
    picture(&mut app, "share");
    assert!(app.has("share.leave-out.trailer") && app.has("share.leave-out.env"));
    assert_eq!(
        app.node("share.status").name,
        "Goes to codeberg.org/studio/my-desktop"
    );
}

#[test]
fn leaving_out_and_publishing_by_click() {
    let (mut app, service) = open(Fake::default());
    app.click("share.leave-out.trailer");
    app.wait();
    assert_eq!(app.node("share.leave-out.trailer").name, "Put back");
    assert!(app.node("share.copy-link").disabled);
    app.click("share.publish");
    app.wait();
    assert_eq!(
        service.with(|f| f.done.iter().filter(|a| matches!(a, Ask::Share(_))).count()),
        1
    );
    picture(&mut app, "share-publishing");
}
