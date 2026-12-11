//! Kitty graphics placements: where each picture a program sent sits on the grid, and its
//! pixels as a texture, converted once per image generation rather than per frame.
use super::Screen;
use fibo_core::terminal::{
    Vt,
    libghostty_vt::{self, kitty::graphics},
};
use gpui::{Bounds, Pixels, RenderImage, Window, point, px, size};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// One placement in the viewport, in device pixels from its top-left cell.
pub struct Picture {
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
        let mut drawn = Vec::new();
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
            drawn.push((
                placement.z()?,
                Picture {
                    col: info.viewport_col,
                    row: info.viewport_row,
                    x_offset: placement.x_offset()?,
                    y_offset: placement.y_offset()?,
                    width: info.pixel_width,
                    height: info.pixel_height,
                    image: texture,
                },
            ));
        }
        // Lower z first, so a picture placed over another covers it.
        drawn.sort_by_key(|(z, _)| *z);
        out.pictures.extend(drawn.into_iter().map(|(_, p)| p));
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

/// Pictures over the cells they cover, clipped to the grid. Drawn above the text: the
/// cells under a picture are blank in what Codex, Grok and kitten icat send.
pub fn paint(sc: &mut Screen, bounds: Bounds<Pixels>, cell: (Pixels, Pixels), window: &mut Window) {
    for texture in sc.retired_pictures.drain(..) {
        let _ = window.drop_image(texture);
    }
    let scale = window.scale_factor();
    let device = |v: u32| px(v as f32 / scale);
    for p in &sc.pictures {
        let at = Bounds::new(
            point(
                bounds.left() + cell.0 * p.col as f32 + device(p.x_offset),
                bounds.top() + cell.1 * p.row as f32 + device(p.y_offset),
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
