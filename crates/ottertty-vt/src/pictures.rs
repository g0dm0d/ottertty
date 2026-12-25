//! Pictures that programs show with the kitty graphics protocol.

use crate::{Result, Term};
use libghostty_vt::{
    kitty::graphics::ImageFormat,
    render::{ImageIteration, ImageLayer, ImageProtocol},
    sys,
};
use std::sync::Once;

/// One picture to draw: a piece of one stored image, placed in cells of the
/// view. Position and size are in cells from the top left of the view and can
/// lie partly outside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub id: PictureId,
    pub layer: PictureLayer,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// x, y, width and height in the picture's pixels.
    pub source: [u32; 4],
    /// The order within a layer.
    z: i32,
}

/// Which stored image a [`Picture`] shows. The generation is part of the
/// identity: sending the image again under the same ID gives a new generation,
/// and the old one is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PictureId {
    pub image: u32,
    pub generation: u64,
}

/// Where a picture is drawn relative to the text. The order is the drawing
/// order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PictureLayer {
    BelowBackground,
    BelowText,
    AboveText,
}

/// The pixels of one stored picture, as 8-bit RGBA, row by row from the
/// top left.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The PNG decoder is a process-global setting: it must be installed before
/// any terminal is used, and only once. Both [`Term::new`] and
/// [`Term::restore`] call this first.
static PNG_DECODER: Once = Once::new();

pub(crate) fn install_png_decoder() -> Result<()> {
    let mut error = None;
    PNG_DECODER.call_once(|| {
        error = sys::PNG_DECODER.install_with(|| Box::leak(Box::new(sys::RustPngDecoder::new()))).err();
    });
    match error {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

impl Term {
    /// The pixels of the stored picture `id`, in any stored format turned into
    /// 8-bit RGBA. None when the picture is gone or its generation is another
    /// one, so a stale ID draws nothing.
    pub fn picture_pixels(&self, id: PictureId) -> Result<Option<Pixels>> {
        let graphics = self.inner.kitty_graphics()?;
        let Some(image) = graphics.image(id.image) else {
            return Ok(None);
        };
        if image.generation()? != id.generation {
            return Ok(None);
        }
        let (width, height) = (image.width()?, image.height()?);
        // The pixels are always decoded and uncompressed, but they are not
        // there until a transmission that is still under way finishes.
        let Some(data) = image.data()? else {
            return Ok(None);
        };
        Ok(to_rgba(data, image.format()?).map(|rgba| Pixels { width, height, rgba }))
    }
}

/// None for a format that a newer libghostty may add.
fn to_rgba(data: &[u8], format: ImageFormat) -> Option<Vec<u8>> {
    Some(match format {
        // PNG is stored decoded.
        ImageFormat::Rgba | ImageFormat::Png => data.to_vec(),
        ImageFormat::Rgb => data.as_chunks().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect(),
        ImageFormat::GrayAlpha => data.as_chunks().0.iter().flat_map(|&[v, a]| [v, v, v, a]).collect(),
        ImageFormat::Gray => data.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        _ => return None,
    })
}

/// Reads one placement of an image iteration. None skips it: a protocol or a
/// layer this renderer doesn't know must not break the window when a newer
/// libghostty adds one.
fn picture(iter: &ImageIteration<'_, '_>, cell: (u32, u32)) -> Result<Option<Picture>> {
    let Ok(ImageProtocol::Kitty) = iter.protocol() else {
        return Ok(None);
    };
    let Ok(layer) = iter.layer() else {
        return Ok(None);
    };
    Ok(Some(Picture {
        id: PictureId { image: iter.image_id()?, generation: iter.image_generation()? },
        layer: match layer {
            ImageLayer::BelowBackground => PictureLayer::BelowBackground,
            ImageLayer::BelowText => PictureLayer::BelowText,
            ImageLayer::AboveText => PictureLayer::AboveText,
        },
        // The window's cell can differ from the one the terminal knows, so everything is in cells.
        x: iter.viewport_col()? as f32 + iter.cell_offset_x()? as f32 / cell.0 as f32,
        y: iter.viewport_row()? as f32 + iter.cell_offset_y()? as f32 / cell.1 as f32,
        width: iter.pixel_width()? as f32 / cell.0 as f32,
        height: iter.pixel_height()? as f32 / cell.1 as f32,
        source: [iter.source_x()?, iter.source_y()?, iter.source_width()?, iter.source_height()?],
        z: iter.z()?,
    }))
}

/// Reads a whole image iteration into `out`, in drawing order: by layer, then
/// z, then image ID. Call it only when the placements generation changed.
pub(crate) fn read(iter: &mut ImageIteration<'_, '_>, cell: (u32, u32), out: &mut Vec<Picture>) -> Result<()> {
    while let Some(p) = iter.next() {
        if let Some(p) = picture(p, cell)? {
            out.push(p);
        }
    }
    out.sort_by_key(|p| (p.layer, p.z, p.id.image));
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{Frame, PictureLayer, Term, Text};

    /// Two pixels side by side, red and half transparent blue.
    const RGBA: &str = "\x1b_Ga=T,f=32,s=2,v=1,i=5,q=2;/wAA/wAA/4A=\x1b\\";
    /// One pixel.
    const PNG: &str = "\x1b_Ga=T,f=100,i=7,c=4,r=2,q=2;iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==\x1b\\";

    fn term() -> Term {
        let mut t = Term::new(20, 5).unwrap();
        t.set_cell_size(10, 20);
        t.resize(20, 5).unwrap();
        t
    }

    fn picture(size: u32) -> String {
        // Sent as raw RGB, base64 of zeros.
        let data = "AAAA".repeat((size * size) as usize);
        format!("\x1b_Ga=T,f=24,s={size},v={size},i=9,q=2;{data}\x1b\\")
    }

    #[test]
    fn a_picture_has_a_place_and_pixels() {
        let mut t = term();
        let mut f = Frame::default();
        t.feed(b"ab\r\nab").unwrap();
        t.frame(&mut f).unwrap();
        assert!(f.pictures.is_empty());
        t.feed(PNG.as_bytes()).unwrap();
        assert!(t.frame(&mut f).unwrap());
        let [p] = &f.pictures[..] else { panic!("{:?}", f.pictures) };
        assert_eq!((p.x, p.y, p.width, p.height), (2., 1., 4., 2.));
        assert_eq!((p.id.image, p.layer, p.source), (7, PictureLayer::AboveText, [0, 0, 1, 1]));
        let pixels = t.picture_pixels(p.id).unwrap().unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.rgba.len()), (1, 1, 4));
        // Reading the text in between must not hide a change.
        t.view_text().unwrap();
        t.feed(b"\x1b_Ga=d,d=I,i=7\x1b\\").unwrap();
        assert!(t.frame(&mut f).unwrap() && f.pictures.is_empty());
        t.view_text().unwrap();
        t.feed(format!("\x1b[2;3H{PNG}").as_bytes()).unwrap();
        assert!(t.frame(&mut f).unwrap());
        // Nothing changed.
        assert!(!t.frame(&mut f).unwrap());
        assert_eq!(f.pictures.len(), 1);
        // Sent again with other pixels: another generation, and the old one is gone.
        let old = f.pictures[0].id;
        t.feed(RGBA.replace("i=5", "i=7").as_bytes()).unwrap();
        t.frame(&mut f).unwrap();
        assert!(t.picture_pixels(old).unwrap().is_none());
        let new = f.pictures.iter().find(|p| p.id.image == 7).unwrap().id;
        assert_eq!(t.picture_pixels(new).unwrap().unwrap().rgba, [255, 0, 0, 255, 0, 0, 255, 128]);
    }

    #[test]
    fn layers_come_in_drawing_order() {
        let mut t = term();
        for (id, z) in [(1, 5), (2, -1), (3, -2_000_000_000), (4, 1)] {
            t.feed(PNG.replace("i=7", &format!("i={id},z={z}")).as_bytes()).unwrap();
        }
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        let order: Vec<_> = f.pictures.iter().map(|p| (p.id.image, p.layer)).collect();
        use PictureLayer::*;
        assert_eq!(order, [(3, BelowBackground), (2, BelowText), (4, AboveText), (1, AboveText)]);
    }

    #[test]
    fn it_scrolls_with_the_text() {
        let mut t = term();
        let mut f = Frame::default();
        t.feed(PNG.as_bytes()).unwrap();
        t.feed(b"\r\n1\r\n2\r\n3\r\n4").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.pictures[0].y, -1.);
        t.feed(b"\r\n5").unwrap();
        t.frame(&mut f).unwrap();
        assert!(f.pictures.is_empty());
        t.scroll(crate::Scroll::Top).unwrap();
        t.frame(&mut f).unwrap();
        assert_eq!(f.pictures[0].y, 0.);
    }

    #[test]
    fn a_copy_stays_the_same() {
        let mut t = term();
        t.feed(PNG.as_bytes()).unwrap();
        let mut copy = Term::restore(&t.snapshot().unwrap()).unwrap();
        // The window's own cell is for the mouse only.
        copy.set_cell_size(33, 44);
        let same = |t: &mut Term, copy: &mut Term| {
            let (mut a, mut b) = (Frame::default(), Frame::default());
            t.frame(&mut a).unwrap();
            copy.frame(&mut b).unwrap();
            let places =
                |f: &Frame| f.pictures.iter().map(|p| (p.id.image, p.x, p.y, p.width, p.height)).collect::<Vec<_>>();
            assert_eq!(places(&a), places(&b));
            assert_eq!(t.cursor().unwrap(), copy.cursor().unwrap());
            for p in &b.pictures {
                assert!(copy.picture_pixels(p.id).unwrap().is_some());
            }
            places(&a).len()
        };
        assert_eq!(same(&mut t, &mut copy), 1);
        // Its size in cells follows from the size of a cell.
        for (cell, wide) in [((10, 20), 4.), ((20, 40), 2.)] {
            t.set_cell_size(cell.0, cell.1);
            t.resize(20, 5).unwrap();
            copy.follow_size(20, 5, Some(cell)).unwrap();
            for term in [&mut t, &mut copy] {
                term.feed(b"\x1b[H\x1b_Ga=d,d=A\x1b\\").unwrap();
                term.feed(picture(40).as_bytes()).unwrap();
            }
            assert_eq!(same(&mut t, &mut copy), 1);
            let mut f = Frame::default();
            copy.frame(&mut f).unwrap();
            assert_eq!(f.pictures[0].width, wide);
        }
        copy.follow_size(20, 5, None).unwrap();
        assert_eq!(same(&mut t, &mut copy), 1);
    }

    #[test]
    fn placeholders_are_no_text() {
        let mut t = term();
        t.feed(PNG.replace("a=T", "a=T,U=1").as_bytes()).unwrap();
        t.feed("\x1b[38;5;7m\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}\x1b[mx".as_bytes()).unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        assert!(!f.pictures.is_empty());
        assert!(f.rows[0].cells[..2].iter().all(|c| c.text == Text::Blank));
        assert_eq!(f.rows[0].cells[2].text, Text::Char('x'));
    }

    #[test]
    fn files_are_not_read() {
        let path = std::env::temp_dir().join(format!("ottertty-picture-{}", std::process::id()));
        std::fs::write(&path, [0; 3]).unwrap();
        // base64 of the path.
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let name: String = path
            .to_str()
            .unwrap()
            .as_bytes()
            .chunks(3)
            .map(|c| {
                let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
                (0..4)
                    .map(|i| if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
                    .collect::<String>()
            })
            .collect();
        for kind in ["f", "t"] {
            let mut t = term();
            t.feed(format!("\x1b_Ga=T,f=24,s=1,v=1,i=3,t={kind};{name}\x1b\\").as_bytes()).unwrap();
            let mut f = Frame::default();
            t.frame(&mut f).unwrap();
            assert!(f.pictures.is_empty());
        }
        assert!(path.exists());
        std::fs::remove_file(path).unwrap();
    }
}
