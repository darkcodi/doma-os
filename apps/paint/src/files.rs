//! Pictures in files and on the clipboard.
//!
//! **Everything that comes from outside is read in [`decode`].** Doma gets a program of its own for that, which can do nothing
//! but read a picture (`doma-pictures`). Then only that function changes.

use std::{
    fs,
    io::{self, Cursor, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};

use crate::{
    doc::on_ground,
    image::{Flat, MOST, is_possible},
};

/// The kinds of files that Paint writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    #[default]
    Png,
    Jpeg,
    Bmp,
}

impl Form {
    pub const ALL: [Form; 3] = [Form::Png, Form::Jpeg, Form::Bmp];

    /// By the ending of its name, if it is one of them.
    pub fn of(path: &Path) -> Option<Form> {
        let ending = path.extension()?.to_str()?.to_lowercase();
        let all = Form::ALL.into_iter();
        all.into_iter()
            .find(|form| form.endings().contains(&&*ending))
    }

    pub fn endings(self) -> &'static [&'static str] {
        match self {
            Form::Png => &["png"],
            Form::Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
            Form::Bmp => &["bmp", "dib"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Form::Png => "PNG",
            Form::Jpeg => "JPEG",
            Form::Bmp => "BMP",
        }
    }

    /// Whether something can shine through in it.
    pub fn keeps_see_through(self) -> bool {
        self == Form::Png
    }
}

/// How well a JPEG looks, from 1 to 100. Text in a picture of the screen stays clean with this.
const QUALITY: u8 = 92;

/// Reads a picture. What it says when that doesn't work is for people.
pub fn read(path: &Path) -> Result<Flat, String> {
    let closed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => "The file isn't there any more.".to_string(),
        io::ErrorKind::PermissionDenied => "You aren't allowed to open it.".to_string(),
        _ => format!("The file can't be read: {error}."),
    };
    let data = fs::metadata(path).map_err(closed)?;
    if !data.is_file() {
        return Err("This isn't a file.".into());
    }
    if data.len() > 1 << 30 {
        return Err("The file has more than 1 GB, which is too much for Paint.".into());
    }
    decode(&fs::read(path).map_err(closed)?)
}

/// Makes a picture out of the bytes of a file or of the clipboard.
pub fn decode(bytes: &[u8]) -> Result<Flat, String> {
    let damaged = |_| "The picture is damaged, so Paint can't show it.".to_string();
    let unknown = || "Paint can open PNG, JPEG and BMP. This is something else.".to_string();
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| unknown())?;
    let known = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Bmp];
    if !reader.format().is_some_and(|form| known.contains(&form)) {
        return Err(unknown());
    }
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MOST * 8 + (64 << 20));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(damaged)?;
    let (width, height) = decoder.dimensions();
    if !is_possible(width, height) {
        return Err(too_large(width, height));
    }
    let turned = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(damaged)?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    let picture = picture.into_rgba8();
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let pixels = picture.into_raw().as_chunks::<4>().0.to_vec();
    Ok(Flat {
        width,
        height,
        pixels,
    })
}

pub fn too_large(width: u32, height: u32) -> String {
    let millions = (u64::from(width) * u64::from(height)).div_ceil(1_000_000);
    format!(
        "It has {width} × {height} pixels, which is {millions} million. Paint can work on up to {} million.",
        MOST / 1_000_000
    )
}

/// The bytes of a file with this picture. `quick` is for the clipboard, where nobody wants to wait for a smaller one.
pub fn encode(mut flat: Flat, form: Form, quick: bool) -> Result<Vec<u8>, String> {
    use image::codecs::{bmp::BmpEncoder, jpeg::JpegEncoder, png};
    let is_see_through = flat.pixels.iter().any(|pixel| pixel[3] < 255);
    if is_see_through && !form.keeps_see_through() {
        on_ground(&mut flat, [255; 4]);
    }
    let (width, height) = (flat.width as u32, flat.height as u32);
    let (color, bytes) = if is_see_through && form.keeps_see_through() {
        (
            image::ExtendedColorType::Rgba8,
            flat.pixels.into_flattened(),
        )
    } else {
        let plain = flat.pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]);
        (image::ExtendedColorType::Rgb8, plain.collect())
    };
    let mut file = Vec::new();
    let written = match form {
        Form::Png => {
            let small = if quick {
                png::CompressionType::Fast
            } else {
                png::CompressionType::Default
            };
            png::PngEncoder::new_with_quality(&mut file, small, png::FilterType::Adaptive)
                .write_image(&bytes, width, height, color)
        }
        Form::Jpeg => JpegEncoder::new_with_quality(&mut file, QUALITY)
            .write_image(&bytes, width, height, color),
        Form::Bmp => BmpEncoder::new(&mut file).write_image(&bytes, width, height, color),
    };
    written
        .map_err(|error| format!("The picture can't be written as {}: {error}.", form.name()))?;
    Ok(file)
}

/// Writes a file so that there is always a whole one: the old one stays until the new one is on the disk beside it.
pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // A link stays a link, and the file it leads to is written.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => "The folder isn't there any more.".to_string(),
        io::ErrorKind::PermissionDenied => "You aren't allowed to write there.".to_string(),
        io::ErrorKind::StorageFull => "There is no room left on the disk.".to_string(),
        io::ErrorKind::ReadOnlyFilesystem => "Nothing can be written there.".to_string(),
        _ => format!("{error}."),
    };
    let old = fs::metadata(path).ok();
    if old.as_ref().is_some_and(|old| old.permissions().readonly()) {
        return Err("The file is protected against changes.".into());
    }
    let (beside, mut file) = beside(folder, path).map_err(failed)?;
    let done = (|| {
        file.write_all(bytes)?;
        if let Some(old) = &old {
            file.set_permissions(fs::Permissions::from_mode(old.mode() & 0o7777))?;
        }
        file.sync_all()?;
        fs::rename(&beside, path)?;
        // The new name is on the disk as well. If that fails, everything is there all the same.
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
        Ok(())
    })();
    done.map_err(|error| {
        let _ = fs::remove_file(&beside);
        failed(error)
    })
}

/// A new file in the same folder, so that it can take the place of the other one in one step.
fn beside(folder: &Path, path: &Path) -> io::Result<(PathBuf, fs::File)> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o666);
    let mut at = 0;
    loop {
        let mut name = std::ffi::OsString::from(".");
        name.push(path.file_name().unwrap_or_default());
        name.push(format!(".{}-{at}", std::process::id()));
        let beside = folder.join(name);
        match options.open(&beside) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && at < 100 => at += 1,
            other => return other.map(|file| (beside, file)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Image;

    fn drawn(see_through: bool) -> Flat {
        let ground = if see_through { [0; 4] } else { [255; 4] };
        let mut image = Image::plain(40, 30, ground);
        image.fill(5, 5, 20, 10, [200, 30, 0, 255]);
        image.fill(
            10,
            10,
            5,
            5,
            [0, 30, 200, if see_through { 100 } else { 255 }],
        );
        image.all()
    }

    #[test]
    fn png_and_bmp_come_back_as_they_were() {
        for form in [Form::Png, Form::Bmp] {
            for quick in [false, true] {
                let bytes = encode(drawn(false), form, quick).unwrap();
                assert_eq!(decode(&bytes).unwrap(), drawn(false), "{}", form.name());
            }
        }
    }

    #[test]
    fn what_shines_through_stays_in_png_and_becomes_white_elsewhere() {
        let bytes = encode(drawn(true), Form::Png, false).unwrap();
        assert_eq!(decode(&bytes).unwrap(), drawn(true));
        for form in [Form::Jpeg, Form::Bmp] {
            let back = decode(&encode(drawn(true), form, false).unwrap()).unwrap();
            assert!(back.get(38, 28).unwrap().iter().all(|part| *part > 250));
        }
    }

    #[test]
    fn what_cant_be_shown_says_why() {
        assert!(decode(b"hello").unwrap_err().contains("PNG, JPEG and BMP"));
        let mut broken = encode(drawn(false), Form::Png, false).unwrap();
        broken.truncate(60);
        assert!(decode(&broken).unwrap_err().contains("damaged"));
        // A head that promises more than any computer has.
        let mut bomb = encode(drawn(false), Form::Bmp, false).unwrap();
        bomb[18..22].copy_from_slice(&30_000i32.to_le_bytes());
        bomb[22..26].copy_from_slice(&30_000i32.to_le_bytes());
        assert!(decode(&bomb).unwrap_err().contains("900 million"));
    }

    #[test]
    fn writing_replaces_a_file_at_once_and_keeps_what_belongs_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let (file, link) = (folder.path().join("a.png"), folder.path().join("link.png"));
        write(&file, b"first").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink("a.png", &link).unwrap();
        write(&link, b"second").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"second");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::read_dir(folder.path()).unwrap().count(),
            2,
            "nothing is left over"
        );
        // Whatever goes wrong, the old one is still there.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).unwrap();
        assert!(write(&file, b"third").unwrap_err().contains("protected"));
        assert_eq!(fs::read(&file).unwrap(), b"second");
        assert!(write(&folder.path().join("gone/a.png"), b"x").is_err());
    }
}
