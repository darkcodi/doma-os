//! The window of Share and its questions, as in the design.

use crate::ask::Load;
use crate::fold::fold;
use crate::model::{
    Caution, Dialog, FileKind, Foot, Form, Handing, Mode, Outcome, Row, SettingIcon, Share,
};
use crate::ui::{self, TallList, foot};
use crate::words::{last, plain, size};
use doma_toolkit::*;

/// The control IDs, all in one place. Those of the design come from there.
pub mod ids {
    pub const LIST: &str = "share.list";
    pub const NOTE: &str = "share.note";
    pub const STATUS: &str = "share.status";
    pub const PROGRESS: &str = "share.progress";
    pub const FORM: &str = "share.form.";
    pub const LEAVE_OUT: &str = "share.leave-out.";
    pub const UNFOLD: &str = "share.unfold.";
    pub const ITEM: &str = "share.item.";
    pub const COPY_LINK: &str = "share.copy-link";
    pub const PUBLISH: &str = "share.publish";
    pub const SAVE: &str = "share.save";
    pub const CHOOSE_REPOSITORY: &str = "share.choose-repository";
    pub const STOP: &str = "share.stop";
    pub const SHOW: &str = "share.show";
    pub const TRY_AGAIN: &str = "share.try-again";
    pub const OTHER_FILES: &str = "share.other-files";
    pub const MODE: &str = "share.mode.";
    pub const AS_FILE: &str = "share.as.file";
    pub const AS_FOLDER: &str = "share.as.folder";
    pub const DRIVE: &str = "share.drive.";
    pub const LOOK_AGAIN: &str = "share.look-again";
    pub const ADD: &str = "share.add-files";
    pub const REMOVE: &str = "share.remove.";
    pub const ENCRYPT: &str = "share.encrypt";
    pub const PASSPHRASE: &str = "share.passphrase";
    pub const REPEAT: &str = "share.passphrase-again";

    pub const CANCEL: &str = "alert.cancel";
    pub const ELSEWHERE: &str = "alert.elsewhere";
    pub const SAVE_HERE: &str = "alert.save";
    pub const A_FILE: &str = "alert.a-file";
    pub const A_DRIVE: &str = "alert.a-usb-drive";
    pub const NEXT: &str = "alert.next";
    pub const ERASE: &str = "alert.erase-and-write";
    pub const DONE: &str = "alert.done";
}

/// The rows of the list, in logical pixels.
const LINE: f32 = 22.0;
const CAUTION: f32 = 45.0;
/// How wide the part at the left is, and the gap beside it.
const LEFT: f32 = 224.0;
const BETWEEN: f32 = 14.0;

/// The icon for a file, by its name.
pub fn file_icon(name: &str) -> &'static str {
    match FileKind::of(name) {
        FileKind::Text => "text",
        FileKind::Picture => "image",
        FileKind::Sound => "audio",
        FileKind::Film => "video",
        FileKind::Archive => "archive",
        FileKind::Pdf => "pdf",
        FileKind::Table => "table",
        FileKind::Key => "key",
        FileKind::Toml => "toml",
        FileKind::Other => "file",
    }
}

fn setting_icon(icon: &SettingIcon) -> &str {
    match icon {
        SettingIcon::App(name) => app_icon(name),
        SettingIcon::Shortcut => "shortcuts",
        SettingIcon::Service => "services",
        SettingIcon::Picture => "image",
        SettingIcon::Folder => "folder",
        SettingIcon::Other => "settings",
    }
}

/// The icon of an app, by its name in nixpkgs. The look has some of the well-known ones.
pub fn app_icon(name: &str) -> &str {
    const DRAWN: [&str; 21] = [
        "firefox",
        "blender",
        "gimp",
        "inkscape",
        "libreoffice",
        "thunderbird",
        "vlc",
        "audacity",
        "obs",
        "signal",
        "steam",
        "chromium",
        "krita",
        "kdenlive",
        "vscodium",
        "godot",
        "freecad",
        "keepassxc",
        "telegram",
        "mpv",
        "calibre",
    ];
    // `obs-studio` and `signal-desktop` are two of them, too, and so is `kdePackages.kdenlive`.
    let name = name.rsplit('.').next().unwrap_or(name);
    let short = name.split(['-', '_']).next().unwrap_or(name);
    DRAWN
        .iter()
        .find(|n| **n == short)
        .copied()
        .unwrap_or("app")
}

/// `trailer` for `trailer.mp4` and `env` for `.env`: the end of a control ID, as in the design. Two files with one name get
/// their folders, too.
pub fn short_id(path: &str, rows: &[Row]) -> String {
    let stem = |path: &str| {
        let name = last(path).trim_start_matches('.').to_string();
        match name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem.to_string(),
            _ => name,
        }
    };
    let short = stem(path);
    let paths = rows.iter().filter_map(|row| match row {
        Row::Warning(caution) => caution.path.as_deref(),
        _ => None,
    });
    let same: std::collections::BTreeSet<&str> = paths.filter(|p| stem(p) == short).collect();
    match same.len() {
        0 | 1 => short,
        _ => path.trim_start_matches("~/").into(),
    }
}

/// The main window.
pub fn main_view(share: &Share, at: Option<usize>, cx: &ViewCx) -> View {
    let look = cx.look();
    let forms = Form::ALL.map(|form| {
        column([
            radio(
                format!("{}{}", ids::FORM, form.id()),
                form.title(),
                share.form() == form,
            ),
            text(form.detail())
                .soft()
                .small()
                .paddings(0.0, 0.0, 0.0, 20.0)
                .margins(-1.0, 0.0, 0.0, 0.0),
        ])
        .paddings(2.0, 0.0, 5.0, 0.0)
        .rigid()
    });
    let stays = [
        "All other files",
        "Passwords and encrypted files",
        "Sign-ins and paired devices",
        "Displays and disks",
        "Names of your computers",
        "History",
    ];
    let left = column([
        group(
            "share.hand-over",
            "Hand it over as",
            [radios("share.form", "Hand it over as", forms)],
        ),
        group(
            "share.stays",
            "Stays behind",
            stays.map(|line| text(line).soft()),
        )
        .margins(14.0, 0.0, 0.0, 0.0),
    ])
    .margins(-1.0, 0.0, 0.0, 0.0)
    .width(LEFT)
    .rigid();

    let mut note = Vec::new();
    note.push(
        label(ids::NOTE, share.stays_behind().unwrap_or_default())
            .soft()
            .small()
            .grow(),
    );
    if share.form().carries_extra() {
        note.push(button(ids::OTHER_FILES, "Other files…").compact());
    }
    let right = column([
        text("Everything that goes along").strong(),
        list(share, at, cx)
            .surface(Part::Sunk)
            .margins(1.0, 1.0, 1.0, 1.0),
        row(note).gap(8.0).rigid(),
    ])
    .gap(7.0)
    .grow();
    column([
        row([left, right])
            .align(Align::Stretch)
            .gap(BETWEEN)
            .paddings(12.0, 12.0, 0.0, 12.0)
            .grow(),
        bottom(share, look),
    ])
}

fn bottom(share: &Share, look: &Look) -> View {
    let mut before = Vec::new();
    match share.foot() {
        Foot::Quiet(words) => before.push(label(ids::STATUS, words).soft().grow()),
        Foot::Good(words) => before.push(label(ids::STATUS, words).ink(Paint::Yes).grow()),
        Foot::Bad(words) => before.push(label(ids::STATUS, words).ink(Paint::No).wrapped().grow()),
        Foot::Busy { text, percent } => {
            before.push(label(ids::STATUS, text).busy(true).grow());
            if let Some(percent) = percent {
                before.push(
                    progress(ids::PROGRESS, "How far it is", f64::from(percent) / 100.0)
                        .width(120.0),
                );
            }
        }
    }
    let mut buttons = Vec::new();
    if share.can_stop() {
        buttons.push(button(ids::STOP, "Stop"));
    } else {
        if matches!(share.handing(), Handing::Done(Outcome::Saved(_))) {
            buttons.push(button(ids::SHOW, "Show in Explorer"));
        }
        if share.form() == Form::Repository {
            let words = if share.copied() {
                "Copied"
            } else {
                "Copy Link"
            };
            buttons.push(button(ids::COPY_LINK, words).enabled(share.link().is_some()));
        }
        let main = share.main_button();
        buttons.push(button(main.id, main.text).on_return().enabled(main.enabled));
    }
    foot(look, row(before).gap(10.0), buttons)
        .paddings(12.0, 24.0, 12.0, 12.0)
        .rigid()
}

fn list(share: &Share, at: Option<usize>, cx: &ViewCx) -> View {
    let rows = share.rows();
    if let Some(failure) = share.list_failure() {
        let words = plain(&failure.text);
        let again = button(ids::TRY_AGAIN, "Try again");
        return problem(
            "share.trouble",
            "Doma can’t say what goes along",
            words,
            again,
        );
    }
    if share.review().is_none() {
        return ui::empty("Looking at everything that goes along");
    }
    if rows.is_empty() {
        return ui::empty("Your setup is as Doma came, and nothing else goes along.");
    }
    let strong = cx.look().text(Type::Strong);
    let heights = rows.iter().map(|row| match row {
        Row::Warning(caution) => CAUTION + strong.line * (detail(caution, cx).len() - 1) as f32,
        Row::Gone { .. } => CAUTION,
        _ => LINE,
    });
    TallList {
        id: ids::LIST,
        name: "Everything that goes along",
        heights: heights.collect(),
        at,
    }
    .show(cx, |n| line(&rows[n], rows, cx))
}

/// What a warning means, in lines. Doma's own words fit into one. The service's can be longer, and nothing of them may
/// hide behind dots.
fn detail(caution: &Caution, cx: &ViewCx) -> Vec<String> {
    if matches!(
        caution.kind.as_str(),
        "large" | "looks-secret" | "own-picture"
    ) {
        return vec![caution.detail.clone()];
    }
    let sizes = &cx.look().size;
    // Everything else in the window: its edges, what is at the left, the frame of the list, its scroll bar, and the row.
    let around = 2.0 * 12.0 + LEFT + BETWEEN + 2.0 + sizes.scroll.width;
    let button = if caution.can_be_left_out { 83.0 } else { 0.0 };
    let room = cx.window_size().0 - around - 2.0 * 9.0 - sizes.icon_medium - 9.0 - button;
    fold(&caution.detail, room, cx.look().text(Type::Body).size)
}

fn line(row_: &Row, rows: &[Row], cx: &ViewCx) -> View {
    let look = cx.look();
    let small = look.size.icon_small;
    let item = |id: &str, icon_name: &str, name: &str, detail: View| {
        row([
            icon(icon_name, small),
            text(name).cut_middle().grow(),
            detail,
        ])
        .gap(look.size.list.gap)
        .paddings(
            0.0,
            look.size.list.item_padding,
            0.0,
            look.size.list.item_padding,
        )
        .id(format!("{}{id}", ids::ITEM))
        .name(name)
    };
    let soft = |words: &str| text(words).soft();
    match row_ {
        Row::Warning(caution) => {
            let path = caution.path.as_deref().unwrap_or_default();
            let (words, left) = match caution.left_out {
                true => ("Put back", "left out"),
                false => ("Leave out", ""),
            };
            let mut parts = vec![
                icon(
                    if caution.is_news() { "info" } else { "warn" },
                    look.size.icon_medium,
                ),
                column(
                    std::iter::once(text(caution.title.as_str()).strong()).chain(
                        detail(caution, cx)
                            .into_iter()
                            .map(|line| text(line).soft()),
                    ),
                )
                .grow(),
            ];
            if caution.can_be_left_out {
                let id = format!("{}{}", ids::LEAVE_OUT, short_id(path, rows));
                parts.push(button(id, words).compact());
            }
            row(parts)
                .gap(9.0)
                .paddings(0.0, 9.0, 0.0, 9.0)
                .id(format!("share.warning.{}.{path}", caution.kind))
                .name(caution.title.as_str())
                .value(left)
                .tooltip(format!("{}. {}", caution.title, caution.detail))
                .surface(if caution.left_out || caution.is_news() {
                    Part::Row
                } else {
                    Part::Warning
                })
        }
        Row::Gone { path } => row([
            icon("warn", look.size.icon_medium),
            column([
                text(format!("{} is gone", plain(last(path)))).strong(),
                text("Its entry is still in your profile. Take it out in Explorer.").soft(),
            ])
            .grow(),
        ])
        .gap(9.0)
        .paddings(0.0, 9.0, 0.0, 9.0)
        .id(format!("share.gone.{path}"))
        .name(plain(path))
        .surface(Part::Warning),
        Row::Setting(setting) => {
            let icon_name = match setting.sensitive {
                true => "warn",
                false => setting_icon(&setting.icon),
            };
            let id = if setting.key.is_empty() {
                &setting.name
            } else {
                &setting.key
            };
            item(id, icon_name, &setting.name, soft(&setting.detail))
        }
        Row::Folder {
            path,
            name,
            detail,
            open,
            files,
        } => {
            let turn = glyph(if *open { "down" } else { "right" }).ink(Paint::InkSoft);
            row([
                icon(if *open { "folder-open" } else { "folder" }, small),
                text(name.as_str()).cut_middle(),
                row([turn])
                    .size(look.size.icon_small, look.size.icon_small)
                    .justify(Justify::Center)
                    .rigid()
                    .id(format!("{}{path}", ids::UNFOLD))
                    .role(Kit::Button)
                    .name(format!("Show the {files} files"))
                    .expanded(*open)
                    .clickable(),
                spacer(),
                soft(detail),
            ])
            .gap(look.size.list.gap)
            .paddings(
                0.0,
                look.size.list.item_padding,
                0.0,
                look.size.list.item_padding,
            )
            .id(format!("{}{path}", ids::ITEM))
            .role(Role::Folder)
            .name(name.as_str())
            .expanded(*open)
        }
        Row::File {
            path,
            name,
            detail,
            inside,
            ..
        } => {
            let left = look.size.list.item_padding + if *inside { 23.0 } else { 0.0 };
            item(path, file_icon(path), name, soft(detail))
                .role(Role::File)
                .paddings(0.0, look.size.list.item_padding, 0.0, left)
        }
        Row::Missing { text } => item(text, "info", text, soft("Needed, stays behind")),
    }
}

// Questions

/// The title of a question's window, and how wide it is.
pub fn dialog_window(dialog: &Dialog, look: &Look) -> (String, f32) {
    let inside = |width: f32| {
        let window = &look.size.window;
        width - 2.0 * (window.border + window.frame + window.well)
    };
    let usual = inside(look.size.alert.width);
    match dialog {
        Dialog::Save(_) => ("Save".into(), usual),
        Dialog::Image => ("Build image".into(), usual),
        Dialog::Drives { .. } | Dialog::Erase(_) => ("Write to a USB drive".into(), usual),
        Dialog::OtherFiles(_) => ("Other files".into(), usual),
        Dialog::Choosing(chooser) => (chooser.title.clone(), ui::CHOOSER.0),
    }
}

pub fn dialog_view(share: &Share, dialog: &Dialog, cx: &ViewCx) -> View {
    let look = cx.look();
    let bold = |words: &str| paragraph(words).strong();
    let soft = |words: &str| paragraph(words).soft();
    let cancel = || button(ids::CANCEL, "Cancel").on_escape();
    let question = |icon: &str, parts: Vec<View>, foot: Vec<View>| {
        doma_toolkit::dialog(icon, [column(parts).gap(7.0)], foot)
    };
    match dialog {
        Dialog::Save(save) => {
            let (words, more) = share.save_words(save);
            let icon = match share.form() {
                Form::SingleFile => "toml",
                Form::Image => "disk-image",
                _ => "archive",
            };
            let mut parts = vec![bold(&words), soft(more)];
            if share.form() == Form::Bundle {
                parts.push(radios_across(
                    "share.as",
                    "Save it as",
                    [
                        radio(ids::AS_FILE, "A single file", !share.as_folder()),
                        radio(ids::AS_FOLDER, "A folder", share.as_folder()),
                    ],
                ));
            }
            let ready = save.name.is_some();
            question(
                icon,
                parts,
                vec![
                    cancel(),
                    button(ids::ELSEWHERE, "Elsewhere…").enabled(ready),
                    button(ids::SAVE_HERE, "Save").on_return().enabled(ready),
                ],
            )
        }
        Dialog::Image => {
            let modes = Mode::ALL.map(|mode| {
                column([
                    radio(
                        format!("{}{}", ids::MODE, mode.id()),
                        mode.title(),
                        share.mode() == mode,
                    ),
                    // Below the words of the radio button.
                    row([gap(20.0), paragraph(mode.detail()).soft().small().grow()]),
                ])
            });
            question(
                "usb",
                vec![
                    bold("Where should the image go?"),
                    soft(&share.image_words()),
                    radios("share.mode", "What is on it", modes).gap(4.0),
                ],
                vec![
                    cancel(),
                    button(ids::A_FILE, "A file"),
                    button(ids::A_DRIVE, "A USB drive…"),
                ],
            )
        }
        Dialog::Drives { list, chosen } => {
            let content = match list {
                Load::Loading => ui::empty("Looking for USB drives"),
                Load::Failed(failure) => ui::empty(&failure.text),
                Load::Ready(drives) if drives.is_empty() => {
                    ui::empty("Plug a USB drive in, and look again.")
                }
                Load::Ready(drives) => radios(
                    "share.drive",
                    "Which drive?",
                    drives.iter().map(|drive| {
                        let fits = share.fits(drive);
                        row([
                            radio(
                                format!("{}{}", ids::DRIVE, drive.id),
                                plain(&drive.model),
                                Some(&drive.id) == chosen.as_ref(),
                            )
                            .disabled(!fits)
                            .grow(),
                            text(match fits {
                                true => size(drive.size),
                                false => format!("{}, too small", size(drive.size)),
                            })
                            .soft(),
                        ])
                    }),
                )
                .padding(8.0),
            };
            question(
                "usb",
                vec![
                    bold("Which drive?"),
                    scroll("share.drives", content)
                        .surface(Part::Sunk)
                        .margins(1.0, 1.0, 1.0, 1.0)
                        .height(92.0),
                ],
                vec![
                    button(ids::LOOK_AGAIN, "Look again").enabled(!list.is_loading()),
                    cancel(),
                    button(ids::NEXT, "Next…")
                        .on_return()
                        .enabled(share.chosen_drive().is_some()),
                ],
            )
        }
        Dialog::Erase(drive) => question(
            "usb",
            vec![
                bold(&format!(
                    "Erase the drive “{}, {}”?",
                    plain(&drive.model),
                    size(drive.size)
                )),
                soft("Everything on it is replaced by the image."),
            ],
            vec![
                // The answer that does no harm is the one that `Return` gives.
                button(ids::CANCEL, "Cancel").on_escape().on_return(),
                button(ids::ERASE, "Erase and write"),
            ],
        ),
        Dialog::OtherFiles(files) => {
            let mut lines: Vec<View> = files
                .paths
                .iter()
                .map(|path| {
                    row([
                        icon(file_icon(path), look.size.icon_small),
                        text(plain(crate::words::place(path))).cut_middle().grow(),
                        button(format!("{}{path}", ids::REMOVE), "Take out").compact(),
                    ])
                    .gap(look.size.list.gap)
                    .paddings(1.0, 4.0, 1.0, look.size.list.item_padding)
                })
                .collect();
            if lines.is_empty() {
                lines.push(ui::empty("No files yet"));
            }
            let mut parts = vec![
                bold("These go along just this once."),
                scroll("share.extra", column(lines))
                    .surface(Part::Sunk)
                    .margins(1.0, 1.0, 1.0, 1.0)
                    .height(104.0),
                row([
                    check_box(
                        ids::ENCRYPT,
                        "Encrypt them with a passphrase",
                        files.encrypt,
                    ),
                    spacer(),
                    button(ids::ADD, "Add…").compact(),
                ]),
            ];
            if files.encrypt {
                parts.push(
                    grid(
                        [Track::Fit, Track::Share(1.0, 0.0.into())],
                        [
                            text("Passphrase").text_right(),
                            password_field(ids::PASSPHRASE, files.passphrase.reveal())
                                .name("Passphrase")
                                .grow(),
                            text("Again").text_right(),
                            password_field(ids::REPEAT, files.repeat.reveal())
                                .name("The same passphrase again")
                                .grow(),
                        ],
                    )
                    .gap(8.0)
                    .line_gap(6.0),
                );
            }
            let trouble = files.trouble().filter(|_| !files.passphrase.is_empty());
            parts.push(match trouble {
                Some(trouble) => ui::trouble("share.extra-trouble", trouble),
                None => soft(files.advice()),
            });
            question(
                "key",
                parts,
                vec![
                    cancel(),
                    button(ids::DONE, "Done")
                        .on_return()
                        .enabled(files.trouble().is_none()),
                ],
            )
        }
        Dialog::Choosing(chooser) => ui::chooser_view(chooser, cx),
    }
}
