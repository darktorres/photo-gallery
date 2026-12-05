//! The state of the `Viewport` QObject: the bridge's backing struct (the view and its property values).

use pg_client::viewport::View;

/// The view, and the values of its properties (kept in step by `sync`, so the bindings update).
pub struct ViewportRust {
    /// The view itself: the numbers, the clamping and the region (`pg_client::viewport`).
    pub view: View,
    /// `zoom`: device pixels per image pixel, as the view has it.
    pub zoom: f64,
    /// `ox`: the image's left edge, in logical pixels.
    pub ox: f64,
    /// `oy`: the image's top edge, in logical pixels.
    pub oy: f64,
    /// `dw`: the image's width on screen, in logical pixels.
    pub dw: f64,
    /// `dh`: the image's height on screen, in logical pixels.
    pub dh: f64,
    /// `zoomed`: whether the view is zoomed past the fit.
    pub zoomed: bool,
    /// `pixels`: whether the view is at 1:1.
    pub pixels: bool,
    /// `fitWidth`: the fitted image's width, in device pixels.
    pub fit_width: u32,
    /// `fitHeight`: the fitted image's height, in device pixels.
    pub fit_height: u32,
}
