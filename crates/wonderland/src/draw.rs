//! Drawing the game's own graphics with cairo, kept pixel-sharp.

use gtk::cairo;
use gtk::gdk::RGBA;
use wl_data::{Bitmap, Picture};

/// A picture converted for cairo once, then drawn at any size.
pub struct Surface {
    pub surface: cairo::ImageSurface,
    pub width: f64,
    pub height: f64,
}

impl Surface {
    pub fn from_picture(p: &Picture) -> Option<Self> {
        let (w, h) = (p.width as i32, p.height as i32);
        let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h).ok()?;
        let stride = surface.stride() as usize;
        {
            let mut data = surface.data().ok()?;
            for y in 0..p.height {
                for x in 0..p.width {
                    let [r, g, b] = p.palette[p.pixels[y * p.width + x] as usize & 15];
                    // Rgb24 is a native-endian 0x00RRGGBB word.
                    let px = u32::from_be_bytes([0, r, g, b]).to_ne_bytes();
                    let at = y * stride + x * 4;
                    data[at..at + 4].copy_from_slice(&px);
                }
            }
        }
        Some(Surface {
            surface,
            width: w as f64,
            height: h as f64,
        })
    }

    /// Draw scaled to fit `(w, h)`, centred, with sharp pixels.
    pub fn draw_fit(&self, cr: &cairo::Context, w: f64, h: f64) {
        let scale = (w / self.width).min(h / self.height);
        // Whole-number zoom keeps every pixel the same size, when it fits well.
        let scale = if scale >= 2.0 && scale.fract() < 0.35 {
            scale.floor()
        } else {
            scale
        };
        let (dw, dh) = (self.width * scale, self.height * scale);
        let _ = cr.save();
        cr.translate(((w - dw) / 2.0).round(), ((h - dh) / 2.0).round());
        cr.scale(scale, scale);
        if cr.set_source_surface(&self.surface, 0.0, 0.0).is_ok() {
            cr.source().set_filter(cairo::Filter::Nearest);
            let _ = cr.paint();
        }
        let _ = cr.restore();
    }
}

/// Draw a one-bit icon: ink in `color`, paper left transparent, so it
/// follows the light or dark theme.
pub fn bitmap(cr: &cairo::Context, b: &Bitmap, x: f64, y: f64, scale: f64, color: &RGBA) {
    cr.set_source_rgba(
        color.red() as f64,
        color.green() as f64,
        color.blue() as f64,
        color.alpha() as f64,
    );
    for py in 0..b.height {
        let mut px = 0;
        while px < b.width {
            if !b.get(px, py) {
                px += 1;
                continue;
            }
            // Merge runs of ink into one rectangle.
            let start = px;
            while px < b.width && b.get(px, py) {
                px += 1;
            }
            cr.rectangle(
                x + start as f64 * scale,
                y + py as f64 * scale,
                (px - start) as f64 * scale,
                scale,
            );
        }
    }
    let _ = cr.fill();
}

/// An icon without its 1-pixel frame, which the original drew around
/// every item icon.
pub fn unframed(b: &Bitmap) -> Bitmap {
    let framed = b.width > 2
        && b.height > 2
        && (0..b.width).all(|x| b.get(x, 0) && b.get(x, b.height - 1))
        && (0..b.height).all(|y| b.get(0, y) && b.get(b.width - 1, y));
    if !framed {
        return b.clone();
    }
    let (w, h) = (b.width - 2, b.height - 2);
    let ink = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| b.get(x + 1, y + 1))
        .collect();
    Bitmap {
        name: b.name.clone(),
        width: w,
        height: h,
        ink,
    }
}
