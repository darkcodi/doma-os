//! One frame from the same protected sources as Print. Display coordinates below are always
//! pixels of this frame, including when displays have different scales or negative origins.
use std::{path::PathBuf, sync::Arc};

use doma_portal::{
    dialogs::{
        self, Answer, Asking, FilesRequest, Filter, Pattern, Purpose, Request,
        share::{Kind, Source},
    },
    screen::{Display, Screen},
    service::screenshot,
};
use doma_toolkit::{Picture, Rect, Size};

use crate::APP;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub part: Rect,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub picture: Arc<Picture>,
    pub monitors: Vec<Monitor>,
}

pub fn bounds(picture: &Picture) -> Rect {
    Rect::from_size(Size::new(picture.width as i32, picture.height as i32))
}

pub fn crop(picture: &Arc<Picture>, part: Rect) -> Arc<Picture> {
    if bounds(picture) == part {
        return picture.clone();
    }
    let part = part.intersect(bounds(picture));
    let mut pixels = Vec::with_capacity(part.area() as usize);
    for y in part.y..part.bottom() {
        let start = y as usize * picture.width as usize + part.x as usize;
        pixels.extend_from_slice(&picture.pixels[start..start + part.width as usize]);
    }
    Arc::new(Picture {
        width: part.width as u32,
        height: part.height as u32,
        pixels: pixels.into(),
    })
}

fn monitors(displays: &[Display], whole: Rect) -> Vec<Monitor> {
    let area = displays
        .iter()
        .map(|d| Rect::new(d.at.0, d.at.1, d.size.0, d.size.1))
        .reduce(Rect::union)
        .unwrap_or_default();
    let place = |at: i32, start: i32, span: i32, pixels: i32| {
        ((f64::from(at - start) * f64::from(pixels)) / f64::from(span.max(1))).round() as i32
    };
    let x = |at| place(at, area.x, area.width, whole.width);
    let y = |at| place(at, area.y, area.height, whole.height);
    displays
        .iter()
        .map(|d| Monitor {
            name: d.name.clone(),
            part: Rect::from_edges(
                x(d.at.0),
                y(d.at.1),
                x(d.at.0 + d.size.0),
                y(d.at.1 + d.size.1),
            ),
        })
        .collect()
}

pub fn windows() -> Result<Vec<Source>, String> {
    let list = Screen::connect()
        .and_then(|mut screen| screen.sources())
        .map_err(|e| e.to_string())?;
    let windows: Vec<_> = list
        .into_iter()
        .filter(|s| s.kind == Kind::Window && s.detail != "snipping")
        .map(|mut source| {
            source.name = dialogs::text::line(&source.name, 100);
            source.detail = dialogs::text::line(&source.detail, 48);
            source
        })
        .collect();
    if windows.is_empty() {
        return Err("There are no windows to capture.".into());
    }
    Ok(windows)
}

fn displays(screen: &mut Screen) -> Result<Vec<Display>, String> {
    let sources = screen.sources().map_err(|e| e.to_string())?;
    Ok(sources
        .into_iter()
        .filter_map(|s| screen.display(&s.id))
        .collect())
}

pub fn take(window: Option<&str>) -> Result<Frame, String> {
    let mut screen = Screen::connect().map_err(|e| e.to_string())?;
    let before = displays(&mut screen)?;
    let shot = screenshot::take(&mut screen, window).map_err(|e| e.to_string())?;
    let picture = Arc::new(Picture {
        width: shot.size.0,
        height: shot.size.1,
        pixels: shot.pixels.as_chunks::<4>().0.iter().copied().collect(),
    });
    let monitors = if window.is_some() {
        Vec::new()
    } else {
        if before.is_empty() || before != displays(&mut screen)? {
            return Err("The displays changed. Take the picture again.".into());
        }
        monitors(&before, bounds(&picture))
    };
    Ok(Frame { picture, monitors })
}

pub async fn choose(handle: String, name: String) -> Result<Option<PathBuf>, String> {
    let asking = Asking {
        id: APP.id.into(),
        name: APP.name.into(),
        window: format!("wayland:{handle}"),
    };
    let request = Request::Files(FilesRequest {
        asking,
        title: "Save as".into(),
        accept: Some("Save".into()),
        purpose: Purpose::Save { name },
        folder: std::env::home_dir()
            .map(|p| p.join("Pictures"))
            .filter(|p| p.is_dir()),
        filters: vec![Filter {
            name: "PNG (*.png)".into(),
            patterns: vec![Pattern::Glob("*.png".into())],
        }],
        filter: Some(0),
        choices: vec![],
        room: false,
    });
    match dialogs::ask(&request).await? {
        Answer::Files { files, .. } => Ok(files.into_iter().next()),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snip_across_two_displays_with_a_negative_origin() {
        let d = |x: i32, w| Display {
            name: x.to_string(),
            at: (x, -40),
            size: (w, 100),
        };
        let screens = monitors(&[d(-100, 100), d(0, 160)], Rect::new(0, 0, 390, 150));
        assert_eq!(screens[0].part, Rect::new(0, 0, 150, 150));
        assert_eq!(screens[1].part, Rect::new(150, 0, 240, 150));
        let picture = Arc::new(Picture {
            width: 390,
            height: 150,
            pixels: (0..390 * 150)
                .map(|i| [(i % 390) as u8, 0, 0, 255])
                .collect(),
        });
        let selected = crop(&picture, Rect::new(149, 12, 2, 2));
        assert_eq!(selected.pixel(0, 0)[0], 149);
        assert_eq!(selected.pixel(1, 1)[0], 150);
    }
}
