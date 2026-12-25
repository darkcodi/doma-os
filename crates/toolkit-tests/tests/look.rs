//! A new color shows up in a running app, without building or starting anything.

mod stage;

use doma_desktop::ToProgram;
use stage::Stage;

#[test]
fn a_new_color_shows_up_while_the_app_runs() {
    let stage = Stage::new("1000x700");
    let look = stage.copy_look();
    let app = stage.start();
    app.click("sample.add");
    // Beside the buttons, where nothing covers the window.
    let pixel = || stage.picture_of("Sample").pixel(3, 45);
    let before = pixel();

    let file = look.join("look.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let old = text
        .lines()
        .find(|line| line.starts_with("face = "))
        .unwrap();
    std::fs::write(&file, text.replace(old, "face = \"#205080\"")).unwrap();
    app.ask(|request| ToProgram::ReloadLook { request })
        .unwrap();
    app.sync();
    assert_ne!(pixel(), before);
    assert_eq!(app.node("sample.clicks").name, "1", "the app went on");
    assert!(app.repaint("main").largest_difference <= 2);

    // A mistake is reported with its place, and nothing changes.
    let good = pixel();
    std::fs::write(&file, text.replace(old, "face = \"#20508\"")).unwrap();
    let refusal = app
        .ask(|request| ToProgram::ReloadLook { request })
        .unwrap_err();
    assert!(refusal.message.contains("look.toml"), "{}", refusal.message);
    app.sync();
    assert_eq!(pixel(), good);
}
