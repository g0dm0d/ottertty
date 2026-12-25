//! Pictures from programs, ready for drawing.
use gpui::{Bounds, Corners, Pixels, Point, RenderImage, Size, Window, point, size};
use image::RgbaImage;
use ottertty_client::Screen;
use ottertty_vt::{Picture, PictureId, PictureLayer};
use std::{collections::HashMap, sync::Arc};

/// The pictures in view, and their pixels as the window wants them.
#[derive(Default)]
pub struct Pictures {
    shown: Vec<Picture>,
    ready: HashMap<PictureId, Arc<RenderImage>>,
}

impl Pictures {
    /// Takes in what the last drawing shows, and lets go of what it doesn't.
    pub fn update(&mut self, screen: &mut Screen, window: &mut Window) {
        let Ok((frame, _)) = screen.frame() else { return };
        if self.shown != frame.pictures {
            self.shown.clone_from(&frame.pictures);
        }
        for p in &self.shown {
            // While a drawing is held back the terminal can be ahead of it, so this may find nothing.
            if !self.ready.contains_key(&p.id)
                && let Some(image) = screen.term().and_then(|t| load(t, p.id))
            {
                self.ready.insert(p.id, image);
            }
        }
        let shown = &self.shown;
        self.ready.retain(|id, image| {
            let keep = shown.iter().any(|p| p.id == *id);
            if !keep {
                // Only frees memory, and there is nothing to do if it can't.
                let _ = window.drop_image(image.clone());
            }
            keep
        });
    }

    pub fn paint(&self, layer: PictureLayer, origin: Point<Pixels>, cell: Size<Pixels>, window: &mut Window) {
        for p in self.shown.iter().filter(|p| p.layer == layer) {
            let Some(image) = self.ready.get(&p.id) else { continue };
            let place = Bounds::new(
                origin + point(cell.width * p.x, cell.height * p.y),
                size(cell.width * p.width, cell.height * p.height),
            );
            let all = image.size(0);
            let whole = whole(place, p.source, (all.width.0 as f32, all.height.0 as f32));
            if let Err(e) = window.paint_image(place, whole, Corners::default(), image.clone(), 0, false) {
                tracing::warn!("can't draw a picture: {e}");
            }
        }
    }
}

/// Where the whole picture would be, if its part `source` fills `place`.
fn whole(place: Bounds<Pixels>, source: [u32; 4], all: (f32, f32)) -> Bounds<Pixels> {
    let [x, y, width, height] = source.map(|n| n as f32);
    let (sx, sy) = (place.size.width / width.max(1.), place.size.height / height.max(1.));
    Bounds::new(place.origin - point(sx * x, sy * y), size(sx * all.0, sy * all.1))
}

fn load(term: &ottertty_vt::Term, id: PictureId) -> Option<Arc<RenderImage>> {
    let mut pixels = term.picture_pixels(id).ok()??;
    // The window wants BGRA.
    pixels.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    let image = RgbaImage::from_raw(pixels.width, pixels.height, pixels.rgba)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn a_part_of_a_picture_fills_its_place() {
        let place = Bounds::new(point(px(100.), px(50.)), size(px(20.), px(40.)));
        assert_eq!(whole(place, [0, 0, 10, 10], (10., 10.)), place);
        // The right lower quarter of a picture of 20 by 20.
        let all = whole(place, [10, 10, 10, 10], (20., 20.));
        assert_eq!(all, Bounds::new(point(px(80.), px(10.)), size(px(40.), px(80.))));
    }
}
