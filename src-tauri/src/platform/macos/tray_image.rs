//! Draws the tray scene straight onto the `NSStatusItem` button.
//!
//! The image is an `NSImage` with a drawing handler rather than a bitmap, so
//! AppKit draws the paths at the display's own scale and redraws them whenever
//! the menu bar's appearance changes. Foreground and track use label colours
//! that resolve against that appearance, so nothing here needs to know whether
//! the menu bar is light or dark. A face with nothing coloured is a template
//! image, which macOS tints itself.
//!
//! Tauri's `set_icon` is never called on macOS: it would replace this image
//! with a PNG round trip.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSBezierPath, NSCellImagePosition, NSColor, NSImage, NSWindingRule, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use tauri::tray::TrayIcon;
use tauri::Runtime;

use crate::tray::scene::{Layer, Paint, Seg, TrayScene};

/// Show `scene` as the status item's image. False when there is no status
/// item to draw on yet, so the caller retries on the next paint.
pub fn apply<R: Runtime>(tray: &TrayIcon<R>, scene: &TrayScene) -> bool {
    let scene = scene.clone();
    tray.with_inner_tray_icon(move |inner| {
        let mtm = MainThreadMarker::new()?;
        let button = inner.ns_status_item()?.button(mtm)?;
        button.setImage(Some(&make_image(&scene)));
        button.setImagePosition(NSCellImagePosition::ImageLeft);
        // tray-icon catches clicks with a subview sized to the button; a new
        // image width resizes the button, so keep that view on it.
        let frame = button.frame();
        for view in button.subviews().iter() {
            view.setFrame(frame);
        }
        Some(())
    })
    .ok()
    .flatten()
    .is_some()
}

/// The system Reduce Motion setting.
pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn make_image(scene: &TrayScene) -> Retained<NSImage> {
    let (w, h) = scene.size();
    let template = scene.is_template();
    let layers = scene.layers();
    let draw = RcBlock::new(move |_rect: NSRect| -> Bool {
        for layer in &layers {
            fill(layer, template);
        }
        Bool::YES
    });
    // Flipped, so the scene's y-down points draw as written.
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(w.into(), h.into()), true, &draw);
    image.setTemplate(template);
    image
}

fn fill(layer: &Layer, template: bool) {
    let color = match layer.paint {
        // A template only uses alpha; macOS supplies the colour.
        _ if template => NSColor::blackColor(),
        Paint::Foreground => NSColor::labelColor(),
        Paint::Track => NSColor::tertiaryLabelColor(),
        Paint::Color(c) => NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(c.0) / 255.0,
            f64::from(c.1) / 255.0,
            f64::from(c.2) / 255.0,
            1.0,
        ),
    };
    color.setFill();
    bezier(&layer.path).fill();
}

fn bezier(path: &[Seg]) -> Retained<NSBezierPath> {
    let p = |q: crate::tray::scene::Point| NSPoint::new(q.x.into(), q.y.into());
    let out = NSBezierPath::bezierPath();
    out.setWindingRule(NSWindingRule::EvenOdd);
    for seg in path {
        match *seg {
            Seg::Move(to) => out.moveToPoint(p(to)),
            Seg::Line(to) => out.lineToPoint(p(to)),
            Seg::Cubic(c1, c2, to) => {
                out.curveToPoint_controlPoint1_controlPoint2(p(to), p(c1), p(c2))
            }
            Seg::Close => out.closePath(),
        }
    }
    out
}
