//! What the design's pages don't show: lists of drop-downs, sliders, progress, tooltips, pages of a wizard, and focus.
//!
//! ```sh
//! cargo run -p doma-toolkit --example states -- pictures 1.0     # as PNG files in a folder
//! ```

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "states",
    name: "States",
};

struct States;

impl App for States {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![
            WindowSpec::new("forms", "Forms", 460.0, 470.0).min_size(460.0, 470.0),
            WindowSpec::new("wizard", "Wizard", 495.0, 333.0).min_size(495.0, 333.0),
            WindowSpec::new("first", "First page", 495.0, 333.0).min_size(495.0, 333.0),
            WindowSpec::new("trial", "Displays", 402.0, 150.0).min_size(402.0, 150.0),
        ]
    }

    fn view(&self, window: &str, _: &ViewCx) -> View {
        match window {
            "wizard" => wizard(
                banner(
                    "disk",
                    "Where Doma goes",
                    "Choose the disk. Everything on it is erased.",
                ),
                column([
                    text("Disks:"),
                    radios(
                        "disk",
                        "Disks",
                        [
                            radio("disk.0", "Samsung SSD 990, 2 TB", true),
                            radio("disk.1", "USB stick, 64 GB", false),
                        ],
                    ),
                    check_box(
                        "disk.encrypt",
                        "Ask for a passphrase before the computer starts",
                        true,
                    ),
                ])
                .gap(8.0),
                wizard_buttons("wizard", true, "Next >", true),
            ),
            "first" => column([
                tall_banner("Doma", "Version 1.0"),
                column([paragraph("This wizard puts Doma onto this computer.")])
                    .padding(16.0)
                    .grow(),
            ]),
            "trial" => {
                let mut left = Countdown::new(15);
                left.set_left(9);
                countdown(
                    "trial",
                    "displays",
                    "Keep this layout?",
                    format!("The previous one returns in {}.", left.words()),
                    left,
                    [
                        button("trial.back", "Go back").on_escape(),
                        button("trial.keep", "Keep this layout").on_return(),
                    ],
                )
            }
            _ => column([
                menu_bar([
                    Menu::new(
                        "menu.file",
                        "File",
                        [MenuItem::new("file.close", "Close").keys("Alt+W")],
                    ),
                    Menu::new(
                        "menu.edit",
                        "Edit",
                        [MenuItem::new("edit.undo", "Undo").keys("Alt+Z")],
                    ),
                ]),
                column([
                    group(
                        "night",
                        "Night light",
                        [
                            radios_across(
                                "night.when",
                                "Night light",
                                [
                                    radio("night.off", "Off", false),
                                    radio("night.on", "From sunset to sunrise", true),
                                    radio("night.never", "Never", false).disabled(true),
                                ],
                            ),
                            check_box("night.lamp", "Also the lamp on the desk", true),
                        ],
                    ),
                    form([
                        line("Volume", slider("volume", "Volume", 0.4, 0.0..=1.0).grow()),
                        line(
                            "Speed",
                            slider("speed", "Speed", 3.0, 1.0..=9.0).steps(1.0).grow(),
                        ),
                        line(
                            "Off",
                            slider("off", "Off", 3.0, 1.0..=9.0).disabled(true).grow(),
                        ),
                        line("Building", progress("building", "Building", 0.42).grow()),
                        line("Waiting", progress("waiting", "Waiting", None).grow()),
                        line("Full", progress("full", "Full", 1.0).grow()),
                        line(
                            "Font",
                            drop_down(
                                "font",
                                Some(1),
                                ["Tahoma", "IBM Plex Mono", "IBM Plex Sans", "Noto Sans CJK"],
                            )
                            .width(180.0),
                        ),
                        line(
                            "Opens",
                            drop_down(
                                "app",
                                Some(0),
                                [
                                    Choice::new("Explorer").icon("explorer"),
                                    Choice::new("Terminal").icon("terminal"),
                                    Choice::new("Firefox").icon("browser").disabled(true),
                                ],
                            )
                            .width(180.0),
                        ),
                        line(
                            "Nothing yet",
                            drop_down("none", None, ["One"])
                                .unchosen("Choose an app")
                                .width(180.0),
                        ),
                        line(
                            "Turned off",
                            drop_down("turned-off", Some(0), ["One"])
                                .disabled(true)
                                .width(180.0),
                        ),
                        line("Name", text_field("name", "Ana").width(180.0)),
                    ]),
                    buttons([
                        button("ok", "OK").on_return(),
                        icon_button("browse", "folder", "Browse").tooltip("Choose another folder"),
                        icon_button("off-icon", "folder", "Browse").disabled(true),
                    ]),
                ])
                .gap(12.0)
                .padding(12.0)
                .grow(),
                status_bar([label("status", "Ready")]),
            ]),
        }
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().unwrap_or_else(|| "pictures".into()));
    let scale = args.next().and_then(|scale| scale.parse().ok());
    std::fs::create_dir_all(&folder)?;
    let start = serde_json::Value::Null;
    let mut app = Harness::with(APP, scale.unwrap_or(1.0), start, Vec::new(), |_, _| States);
    for window in ["forms", "wizard", "first", "trial"] {
        app.activate_window(window);
        write_png(
            &app.picture_of(window),
            folder.join(format!("{window}.png")),
        )?;
    }
    app.activate_window("forms");
    for (name, id) in [("list", "font"), ("list-icons", "app")] {
        app.click(id);
        app.save_picture(folder.join(format!("{name}.png")))?;
        app.press("Esc");
    }
    for id in ["night.on", "night.lamp", "volume", "font", "name", "browse"] {
        while !app.node(id).focused {
            app.press("Tab");
        }
        app.save_picture(folder.join(format!("focus-{id}.png")))?;
    }
    app.hover("browse");
    app.pass(std::time::Duration::from_secs(1));
    app.save_picture(folder.join("tip.png"))
}
