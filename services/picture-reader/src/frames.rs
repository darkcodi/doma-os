//! Pictures that move: GIF, WebP and PNG. One frame after the other, for as long as somebody takes them.

use std::io::{self, Cursor, Write};

use image::{
    AnimationDecoder, Frames, ImageFormat,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};

use crate::{
    No, Small,
    decode::{Kind, kind, limits},
    size,
};

fn frames(file: &[u8]) -> Result<Frames<'_>, No> {
    let bytes = Cursor::new(file);
    Ok(match kind(file) {
        Some(Kind::Known(ImageFormat::Gif)) => GifDecoder::new(bytes)?.into_frames(),
        Some(Kind::Known(ImageFormat::WebP)) => WebPDecoder::new(bytes)?.into_frames(),
        Some(Kind::Known(ImageFormat::Png)) => PngDecoder::with_limits(bytes, limits())?
            .apng()?
            .into_frames(),
        _ => return Err(No::Unknown),
    })
}

/// Writes frames without an end. Waits whenever nobody reads them. Comes back only if there is nothing to show.
pub fn write(file: &[u8], side: u32, out: &mut impl Write) -> io::Result<No> {
    loop {
        let frames = match frames(file) {
            Ok(frames) => frames,
            Err(no) => return Ok(no),
        };
        let mut count = 0;
        // A file that breaks off in the middle moves as far as it goes.
        for frame in frames.map_while(Result::ok) {
            let (time, parts) = frame.delay().numer_denom_ms();
            let picture = frame.into_buffer();
            let small = Small {
                own: picture.dimensions(),
                pixels: size::small(picture.into(), side),
                delay: Some(time / parts.max(1)),
            };
            small.write(out)?;
            count += 1;
        }
        if count == 0 {
            return Ok(No::Damaged);
        }
    }
}
