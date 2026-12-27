//! Pictures are read by a process that has given up its rights. Here it runs on a real system: it is started through the links
//! of the store, the kernel of NixOS holds it, and the viewer and Explorer find it.

use doma_machines::*;

const READER: &str = "/run/current-system/sw/bin/doma-picture-reader";
pub fn test() {
    machine().start();
    started();

    subtest("A picture goes in, and pixels come out");
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="20" height="20" fill="#c80000"/><text x="21" y="15">a</text></svg>"##;
    amber("mkdir -p ~/Pictures");
    amber(format!(
        "printf %s {} > ~/Pictures/drawing.svg",
        quote(drawing)
    ));
    let head = amber(format!(
        "{READER} small 40 drawing < ~/Pictures/drawing.svg | od -An -tu4 -N40 | tr -s ' \\n' ' '"
    ));
    // How it went, the size, and one level of 40 x 20.
    assert_eq!(
        head.trim(),
        "1095585604 0 40 20 1 0 0 1 40 20",
        "how the answer begins"
    );

    subtest("What isn't a picture is said and nothing breaks");
    let head = amber(format!(
        "{READER} small 40 photo < /etc/os-release | od -An -tu4 -N8 | tr -s ' \\n' ' '"
    ));
    assert_eq!(head.trim(), "1095585604 1");

    subtest("The viewer finds the reader and shows the picture");
    greeter();
    sign_in();
    desktop_is_up("amber");
    wait_for_window("taskbar");
    open_app("viewer");
    let shown = shows("viewer", id("viewer.picture"));
    let about = text(&shown["value"]).to_owned();
    assert!(about.starts_with("40x20 "), "{about}");
    machine().screenshot("01-viewer");

    subtest("Explorer opens Pictures with thumbnails");
    open_app("explorer");
    write_into("explorer", id("explorer.address"), "~/Pictures");
    press("ret");
    shows("explorer", id("explorer.item.drawing.svg"));
    screen_settles();
    machine().screenshot("02-thumbnails");
}
