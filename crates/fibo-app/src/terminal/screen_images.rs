//! Kitty graphics placements: where each picture a program sent sits on the grid, and its
//! pixels as a texture, converted once per image generation rather than per frame.
use super::{CellMetrics, Screen};
use fibo_core::terminal::{
    Vt,
    libghostty_vt::{self, kitty::graphics},
};
use gpui::{Bounds, Pixels, RenderImage, Window, point, px, size};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// One placement in the viewport, in device pixels from its top-left cell.
pub struct Picture {
    z: i32,
    image_id: u32,
    pub col: i32,
    pub row: i32,
    pub x_offset: u32,
    pub y_offset: u32,
    pub width: u32,
    pub height: u32,
    pub image: Arc<RenderImage>,
}

/// An image's id, its generation (new pixels, a new frame) and the source rectangle.
type Key = (u32, u64, [u32; 4]);

#[derive(Default)]
pub struct Pictures {
    iter: Option<graphics::PlacementIterator<'static>>,
    textures: FxHashMap<Key, Arc<RenderImage>>,
}

impl Pictures {
    /// Positions move with scrolling and resizing while the pictures stay the same, so
    /// they are read on every capture; pixels are converted only for a new key.
    pub fn update(&mut self, vt: &Vt, out: &mut Screen) -> Result<(), libghostty_vt::Error> {
        out.pictures.clear();
        let terminal = vt.terminal();
        let storage = terminal.kitty_graphics()?;
        let iter = match &mut self.iter {
            Some(iter) => iter,
            none => none.insert(graphics::PlacementIterator::new()?),
        };
        let mut placements = iter.update(&storage)?;
        let mut used = Vec::new();
        while let Some(placement) = placements.next() {
            // Unicode placeholders (tmux) and placements scrolled out of the viewport.
            if placement.is_virtual()? {
                continue;
            }
            let Some(image) = storage.image(placement.image_id()?) else {
                continue;
            };
            let info = placement.placement_render_info(&image, terminal)?;
            if !info.viewport_visible || info.pixel_width == 0 || info.pixel_height == 0 {
                continue;
            }
            let source = [
                info.source_x,
                info.source_y,
                info.source_width,
                info.source_height,
            ];
            let key = (image.id()?, image.generation()?, source);
            let texture = match self.textures.get(&key) {
                Some(texture) => Arc::clone(texture),
                None => {
                    let Some(texture) = texture(&image, source)? else {
                        continue;
                    };
                    self.textures.insert(key, Arc::clone(&texture));
                    texture
                }
            };
            used.push(key);
            out.pictures.push(Picture {
                z: placement.z()?,
                image_id: key.0,
                col: info.viewport_col,
                row: info.viewport_row,
                x_offset: placement.x_offset()?,
                y_offset: placement.y_offset()?,
                width: info.pixel_width,
                height: info.pixel_height,
                image: texture,
            });
        }
        // Kitty breaks ties at the same z by image id.
        out.pictures.sort_by_key(|p| (p.z, p.image_id));
        // Textures no placement shows any more leave the GPU atlas on the next paint.
        let retired = &mut out.retired_pictures;
        self.textures.retain(|key, texture| {
            let keep = used.contains(key);
            if !keep {
                retired.push(Arc::clone(texture));
            }
            keep
        });
        Ok(())
    }
}

/// The source rectangle of a stored image as BGRA, the order GPUI's textures take.
/// libghostty keeps every image decoded: PNG and zlib payloads arrive as plain pixels.
fn texture(
    image: &graphics::Image<'_>,
    [x, y, w, h]: [u32; 4],
) -> Result<Option<Arc<RenderImage>>, libghostty_vt::Error> {
    let (width, height) = (image.width()?, image.height()?);
    let channels = match image.format()? {
        graphics::ImageFormat::Gray => 1,
        graphics::ImageFormat::GrayAlpha => 2,
        graphics::ImageFormat::Rgb => 3,
        graphics::ImageFormat::Rgba => 4,
        _ => return Ok(None),
    };
    let Some(data) = image.data()? else {
        return Ok(None);
    };
    if w == 0
        || h == 0
        || x.saturating_add(w) > width
        || y.saturating_add(h) > height
        || data.len() < width as usize * height as usize * channels
    {
        return Ok(None);
    }
    let mut pixels = image::RgbaImage::new(w, h);
    for (row, out) in pixels.rows_mut().enumerate() {
        let start = ((y as usize + row) * width as usize + x as usize) * channels;
        let line = &data[start..start + w as usize * channels];
        for (px, out) in line.chunks_exact(channels).zip(out) {
            let (r, g, b, a) = match *px {
                [v] => (v, v, v, 255),
                [v, a] => (v, v, v, a),
                [r, g, b] => (r, g, b, 255),
                [r, g, b, a] => (r, g, b, a),
                _ => unreachable!("chunks_exact yields `channels` bytes"),
            };
            out.0 = [b, g, r, a];
        }
    }
    Ok(Some(Arc::new(RenderImage::new(vec![image::Frame::new(
        pixels,
    )]))))
}

/// Kitty reserves the lowest quarter of the signed z range for placements
/// below explicit cell backgrounds. The rest of the negative range is below ink.
pub(super) fn layers(pictures: &[Picture]) -> (&[Picture], &[Picture], &[Picture]) {
    let (negative, above_text) = pictures.split_at(pictures.partition_point(|p| p.z < 0));
    let (below_cells, below_text) =
        negative.split_at(negative.partition_point(|p| p.z < i32::MIN / 2));
    (below_cells, below_text, above_text)
}

pub(super) fn paint(
    pictures: &[Picture],
    bounds: Bounds<Pixels>,
    cell: CellMetrics,
    window: &mut Window,
) {
    if pictures.is_empty() {
        return;
    }
    let scale = window.scale_factor();
    let device = |v: u32| px(v as f32 / scale);
    for p in pictures {
        let at = Bounds::new(
            point(
                bounds.left() + cell.width * p.col as f32 + device(p.x_offset),
                bounds.top() + cell.height * p.row as f32 + device(p.y_offset),
            ),
            size(device(p.width), device(p.height)),
        );
        let _ = window.paint_image(
            bounds,
            at,
            Default::default(),
            Arc::clone(&p.image),
            0,
            false,
        );
    }
}

#[test]
fn kitty_placements_straddle_cell_backgrounds_and_text() {
    let mut vt = Vt::new(40, 8).unwrap();
    vt.set_cell_pixels((16, 34)).unwrap();
    // A recap-style picture and caption share cells. Also place images right
    // on each boundary, in a different order from their stacking order.
    for (id, z) in [
        (10, 0),
        (8, -1),
        (4, -1_073_741_825),
        (9, 1),
        (5, -1_073_741_824),
        (3, -1),
    ] {
        vt.feed(
            format!("\x1b_Ga=T,z={z},f=24,s=1,v=1,c=40,r=8,q=2,i={id},C=1;Bh81\x1b\\").as_bytes(),
        );
    }
    vt.feed(b"\x1b[2;3H\x1b[48;2;3;10;24mYour year");
    let sc = super::capture(&vt).unwrap();
    assert!(
        sc.rows[1]
            .iter()
            .any(|r| r.text.contains("Your year") && r.bg.is_some())
    );
    let (below_cells, below_text, above_text) = layers(&sc.pictures);
    let ids = |layer: &[Picture]| layer.iter().map(|p| p.image_id).collect::<Vec<_>>();
    assert_eq!(ids(below_cells), [4]);
    assert_eq!(ids(below_text), [5, 3, 8]);
    assert_eq!(ids(above_text), [10, 9]);
}
