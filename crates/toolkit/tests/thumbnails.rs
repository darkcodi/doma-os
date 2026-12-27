//! Small pictures of files, loaded beside the interface.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "album",
    name: "Album",
};

struct Album {
    photos: Vec<(PathBuf, SystemTime)>,
    small: Thumbnails,
    arrived: usize,
}

struct Arrived;

/// What reads the pictures of this test, started by it.
#[test]
fn reads_pictures() {
    doma_picture_reader::testing::reader();
}

impl App for Album {
    type Msg = Arrived;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("album", "Album", 420.0, 460.0).min_size(420.0, 460.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        column([
            self.pictures(cx),
            label("album.arrived", self.arrived.to_string()),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<Arrived>) {
        // Somebody writes to the first file.
        if matches!(event.what, What::Key(press) if press.is(Key::F(5))) {
            self.photos[0].1 += Duration::from_secs(1);
        }
    }

    fn message(&mut self, _: Arrived, _: &mut Cx<Arrived>) {
        self.arrived += 1;
    }
}

impl Album {
    fn pictures(&self, cx: &ViewCx) -> View {
        List::new("album.photos", self.photos.len())
            .row_height(40.0)
            .show(cx, |at| {
                let (file, changed) = &self.photos[at];
                let icon = Icon {
                    name: "image".into(),
                    size: 32.0,
                    temporary: false,
                    dims: false,
                };
                let picture = self.small.get(cx, file, *changed, icon.size);
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                row([thumbnail(picture.clone(), icon), text(name.clone())])
                    .id(format!("photo.{name}"))
                    .value(match picture {
                        Some(small) => format!("{}x{}", small.width, small.height),
                        None => "none".into(),
                    })
            })
            .surface(Part::Sunk)
    }
}

fn photo(folder: &Path, name: &str, width: u32, height: u32, color: [u8; 4]) {
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
    picture.save(folder.join(name)).unwrap();
}

fn photos(folder: &Path, names: &[&str]) -> Vec<(PathBuf, SystemTime)> {
    let time = SystemTime::UNIX_EPOCH;
    names.iter().map(|name| (folder.join(name), time)).collect()
}

#[test]
fn small_pictures_come_beside_the_interface_and_stay() {
    let folder = tempfile::tempdir().unwrap();
    photo(folder.path(), "wide.png", 400, 200, [200, 30, 30, 255]);
    photo(folder.path(), "tiny.png", 8, 8, [0, 0, 255, 255]);
    photo(folder.path(), "clear.png", 64, 64, [255, 255, 255, 0]);
    std::fs::write(folder.path().join("broken.png"), b"\x89PNG\r\n\x1a\nno").unwrap();
    // Whoever opens a pipe waits until somebody writes into it.
    let pipe = std::process::Command::new("mkfifo")
        .arg(folder.path().join("pipe.png"))
        .status();
    assert!(pipe.unwrap().success());
    let names = [
        "wide.png",
        "tiny.png",
        "clear.png",
        "broken.png",
        "pipe.png",
        "gone.png",
    ];
    let all = photos(folder.path(), &names);
    doma_picture_reader::testing::read_here("reads_pictures");
    let mut app = Harness::new(APP, move |_, cx| Album {
        photos: all.clone(),
        small: Thumbnails::new(cx, || Arrived),
        arrived: 0,
    });
    app.wait();
    let size = |app: &Harness<Album>, name: &str| app.node(&format!("photo.{name}")).value.clone();
    assert_eq!(size(&app, "wide.png").as_deref(), Some("32x16"));
    assert_eq!(size(&app, "tiny.png").as_deref(), Some("8x8"));
    assert_eq!(size(&app, "clear.png").as_deref(), Some("32x32"));
    for none in ["broken.png", "pipe.png", "gone.png"] {
        assert_eq!(size(&app, none).as_deref(), Some("none"), "{none}");
    }
    let (pixels, most) = app.repaint("album");
    assert!(most <= 2, "{pixels} pixels are up to {most} off");
    if let Ok(folder) = std::env::var("PICTURES") {
        app.save_picture(format!("{folder}/thumbnails.png"))
            .unwrap();
    }

    // Nothing is read again, whatever happens in the window.
    let arrived = app.node("album.arrived").name;
    app.click("photo.tiny.png");
    app.wait();
    assert_eq!(app.node("album.arrived").name, arrived);

    // The file was written again.
    photo(folder.path(), "wide.png", 100, 200, [30, 200, 30, 255]);
    app.press("F5");
    app.wait();
    assert_eq!(size(&app, "wide.png").as_deref(), Some("16x32"));
}
