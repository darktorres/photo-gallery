//! The viewer's view of the image it shows (`pg_client::viewport`): fitted to the window or zoomed, panned, and the
//! region rendered for a zoomed view. QML keeps the gestures, the keys and the signals; the numbers, the clamping and
//! the image URLs are here. Each change is pushed back as the properties the QML binds to.
use crate::bridges::viewport_state::ViewportRust;

use crate::bridges::viewport_bridge::qobject;

use core::pin::Pin;
use cxx_qt::CxxQtType;

use cxx_qt_lib::QString;
use pg_client::image::ImageRequest;
use pg_client::viewport::View;
use pg_model::image::{self, ImageKey};
use pg_model::turns::Turns;

/// A device-pixel count as the `usize` that `image::View` takes (`pg_model::num::index`, which never saturates).
fn px(n: u32) -> usize {
    pg_model::num::index(n)
}

/// The `image://full/` URL of `view` of the file `key` names, or empty when the key doesn't read.
pub fn full_url(key: &QString, view: image::View) -> QString {
    match ImageKey::parse(&key.to_string()) {
        Some(key) => QString::from(&ImageRequest::Full { key, view }.url()),
        None => QString::default(),
    }
}

impl ViewportRust {
    fn of(view: View) -> Self {
        let (fit_width, fit_height) = view.fit_px();
        Self {
            view,
            zoom: view.zoom,
            ox: view.ox,
            oy: view.oy,
            dw: view.dw(),
            dh: view.dh(),
            zoomed: view.zoomed(),
            pixels: view.pixels(),
            fit_width,
            fit_height,
        }
    }
}

impl Default for ViewportRust {
    fn default() -> Self {
        Self::of(View::new())
    }
}

impl qobject::Viewport {
    /// A new image of this size (in image pixels). Returns whether the view was reset (fitted, and the size changed).
    pub fn set_media(mut self: Pin<&mut Self>, fw: f64, fh: f64, real_size: bool) -> bool {
        let reset = self.as_mut().rust_mut().view.set_media(fw, fh, real_size);
        self.sync();
        reset
    }

    /// Whether the image can zoom (a still image). Changing it doesn't reset the view.
    pub fn set_still(mut self: Pin<&mut Self>, still: bool) {
        self.as_mut().rust_mut().view.set_still(still);
        self.sync();
    }

    /// The window's size (logical pixels) and the device pixel ratio. Returns whether the view was reset.
    pub fn set_window(mut self: Pin<&mut Self>, width: f64, height: f64, dpr: f64, real_size: bool) -> bool {
        let reset = self.as_mut().rust_mut().view.set_window(width, height, dpr, real_size);
        self.sync();
        reset
    }

    /// Zoom to `zoom`, keeping the image point under (px, py) where it is.
    pub fn zoom_at(mut self: Pin<&mut Self>, zoom: f64, px: f64, py: f64) {
        self.as_mut().rust_mut().view.set_zoom(zoom, px, py);
        self.sync();
    }

    /// Double-click: fit ↔ 1:1 at the point.
    pub fn toggle_one_to_one(mut self: Pin<&mut Self>, px: f64, py: f64) {
        self.as_mut().rust_mut().view.toggle_one_to_one(px, py);
        self.sync();
    }

    /// Show the image fitted, or at 1:1 in Real Size mode.
    pub fn reset_view(mut self: Pin<&mut Self>, real_size: bool) {
        self.as_mut().rust_mut().view.reset(real_size);
        self.sync();
    }

    /// Pan the image's corner to (ox, oy), kept on screen.
    pub fn pan(mut self: Pin<&mut Self>, ox: f64, oy: f64) {
        self.as_mut().rust_mut().view.pan(ox, oy);
        self.sync();
    }

    /// Push the view's values to the properties (each setter signals its change).
    fn sync(mut self: Pin<&mut Self>) {
        let p = ViewportRust::of(self.view);
        self.as_mut().set_zoom(p.zoom);
        self.as_mut().set_ox(p.ox);
        self.as_mut().set_oy(p.oy);
        self.as_mut().set_dw(p.dw);
        self.as_mut().set_dh(p.dh);
        self.as_mut().set_zoomed(p.zoomed);
        self.as_mut().set_pixels(p.pixels);
        self.as_mut().set_fit_width(p.fit_width);
        self.as_mut().set_fit_height(p.fit_height);
    }

    /// The image (by its key) fitted to `width` × `height` device pixels: its URL.
    pub fn fit_source(&self, key: &QString, width: u32, height: u32) -> QString {
        full_url(key, image::View::Fit(px(width), px(height)))
    }

    /// The region of the image on screen, rendered at the zoom: its URL, or "" when none of it shows.
    pub fn region_source(&self, key: &QString) -> QString {
        match self.view.region() {
            Some(r) => full_url(key, image::View::Region((r.x, r.y, r.w, r.h), px(r.px_w), px(r.px_h))),
            None => QString::default(),
        }
    }

    /// Whether a count of quarter turns (player turns, 0 to 3) swaps the picture's width and height.
    pub fn swaps_axes(&self, turns: i32) -> bool {
        Turns::of(i64::from(turns)).swaps_axes()
    }

    /// The left edge of the region on screen, as a fraction of the image (see `region_source`).
    pub fn region_x(&self) -> f64 {
        self.view.region().map_or(0.0, |r| r.x)
    }

    /// The top edge of the region on screen, as a fraction of the image (see `region_source`).
    pub fn region_y(&self) -> f64 {
        self.view.region().map_or(0.0, |r| r.y)
    }

    /// The width of the region on screen, as a fraction of the image (see `region_source`).
    pub fn region_w(&self) -> f64 {
        self.view.region().map_or(0.0, |r| r.w)
    }

    /// The height of the region on screen, as a fraction of the image (see `region_source`).
    pub fn region_h(&self) -> f64 {
        self.view.region().map_or(0.0, |r| r.h)
    }
}
