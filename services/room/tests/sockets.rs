//! The sockets that lead out of a room. Something outside opens them again later, such as the X server the one to the desktop, so an
//! app must not put a link to somewhere else in their place.

mod common;

use common::Computer;

#[tokio::test(flavor = "multi_thread")]
async fn no_app_replaces_a_socket_that_is_opened_from_outside() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let sound = computer.runtime().join("pulse/native");
    let sound = sound.to_str().unwrap();
    let (said, code) = computer
        .probe("probe", &[], &["replace", sound])
        .end()
        .await;
    assert_eq!(code, 0, "{said:?}");
    // It is in use as the place of something else, which the app can't change.
    assert_eq!(said[sound], "no: 16");
}
