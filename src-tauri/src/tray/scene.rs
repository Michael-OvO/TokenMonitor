//! What the tray icon shows, as vector paths in points (y down).
//!
//! This is the one place the menu bar figure is defined: the avatar face
//! (`docs/assets/avatar.svg`: a disc with two eye cutouts, the right eye a
//! single path that morphs into a closed smiling arc for the wink), the usage
//! bars beside it, the update badge and the Codex reset dot. Each platform backend only fills these
//! paths: AppKit on macOS (`platform::macos::tray_image`), the scanline
//! rasterizer in `tray::raster` elsewhere.

use crate::commands::tray::{BarDisplay, TrayConfig, TrayUtilization};
use crate::reset_dot::ResetDot;

/// Image height in points; the status bar centres an 18 pt image.
pub const HEIGHT: f32 = 18.0;
/// The face's square box at the left of the image.
const FACE: f32 = HEIGHT;
/// Disc radius. The avatar's disc is r = 32 in an 80-unit view box.
const DISC_R: f32 = 7.75;
/// Avatar units → points.
const UNIT: f32 = DISC_R / 32.0;
/// Eyes are drawn larger than the avatar's, which reads too small at 18 pt.
const EYE_GROW: f32 = 1.3;

const BAR_GAP: f32 = 3.5;
/// Windows/Linux trays draw icons smaller than the macOS menu bar, so bars are
/// half again as wide there to keep the same proportion.
#[cfg(target_os = "macos")]
const BAR_W_SCALE: f32 = 1.0;
#[cfg(not(target_os = "macos"))]
const BAR_W_SCALE: f32 = 1.5;
const BAR_W_SINGLE: f32 = 31.0 * BAR_W_SCALE;
const BAR_W_MULTI: f32 = 28.0 * BAR_W_SCALE;
const BAR_H_SINGLE: f32 = 4.0;
const BAR_H_MULTI: f32 = 2.5;
/// Vertical room the bar stack may use, centred on the face.
const BAR_STACK_MAX: f32 = 16.0;

const BADGE_R: f32 = 1.75;
const BADGE_INSET: f32 = 1.9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

// Provider accents, matching `--accent` per provider in app.css.
const CLAUDE: Rgb = Rgb(196, 112, 75);
const CODEX: Rgb = Rgb(74, 123, 157);
const CURSOR: Rgb = Rgb(92, 106, 196);
const KIMI: Rgb = Rgb(139, 111, 212);
const GEMINI: Rgb = Rgb(66, 133, 244);
/// #E8B06F, warm amber.
const BADGE: Rgb = Rgb(232, 176, 111);
const RESET_NEW: Rgb = Rgb(226, 72, 61);
const RESET_SEEN: Rgb = Rgb(142, 142, 147);
/// Room the reset dot takes after the bars when there is no face to sit on.
const DOT_SLOT: f32 = 2.0 * BADGE_R + 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

const fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}

/// How a layer is coloured. Foreground and track follow the menu bar's
/// appearance, which only the backend knows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Foreground,
    Track,
    Color(Rgb),
}

/// One filled path. Every layer fills even-odd, so the eyes are holes.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub path: Vec<Seg>,
    pub paint: Paint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// 0..=1 of the window used.
    pub fraction: f32,
    pub color: Rgb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrayScene {
    /// Whether the face is drawn. Never false with no bars and no title
    /// beside the icon: the tray would show nothing to click.
    pub face: bool,
    pub bars: Vec<Bar>,
    pub badge: bool,
    /// A likely Codex reset: on the face's lower right, clear of the update
    /// badge above it, or after the bars when the face is hidden.
    pub reset_dot: Option<ResetDot>,
    /// 0 = eyes open, 1 = right eye closed in the wink.
    pub wink: f32,
}

impl Default for TrayScene {
    fn default() -> Self {
        Self {
            face: true,
            bars: Vec::new(),
            badge: false,
            reset_dot: None,
            wink: 0.0,
        }
    }
}

impl TrayScene {
    /// Bars appear once any selected provider has a reading; until then the
    /// face stands alone rather than beside empty tracks. `beside_text` says
    /// a title is drawn next to the icon, which lets a hidden face leave the
    /// icon empty.
    pub fn new(
        config: &TrayConfig,
        utilization: TrayUtilization,
        badge: bool,
        beside_text: bool,
    ) -> Self {
        let bars: Vec<(Option<f64>, Rgb)> = selected_providers(config)
            .into_iter()
            .filter_map(|provider| {
                let (value, color) = match provider {
                    "claude" => (utilization.claude, CLAUDE),
                    "codex" => (utilization.codex, CODEX),
                    "cursor" => (utilization.cursor, CURSOR),
                    "kimi" => (utilization.kimi, KIMI),
                    "gemini" => (utilization.gemini, GEMINI),
                    _ => return None,
                };
                Some((value, color))
            })
            .collect();
        let bars = if bars.iter().any(|(value, _)| value.is_some()) {
            // Snap fills to @2x pixels: a reading that moves the fill by less
            // than a pixel leaves the scene equal, so nothing is repainted.
            let steps = (bar_width(bars.len()) * 2.0).round() as f64;
            bars.into_iter()
                .map(|(value, color)| {
                    let fraction = (value.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
                    Bar {
                        fraction: ((fraction * steps).round() / steps) as f32,
                        color,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let face = config.show_icon || (bars.is_empty() && !beside_text);
        Self {
            face,
            bars,
            // The update dot sits on the face.
            badge: badge && face,
            reset_dot: None,
            wink: 0.0,
        }
    }

    pub fn with_reset_dot(mut self, dot: Option<ResetDot>) -> Self {
        self.reset_dot = dot;
        self
    }

    pub fn with_wink(mut self, wink: f32) -> Self {
        self.wink = wink.clamp(0.0, 1.0);
        self
    }

    /// A face with nothing coloured can be a template image, which macOS tints
    /// for the menu bar itself (light, dark, highlighted, inactive display).
    #[cfg(any(target_os = "macos", test))]
    pub fn is_template(&self) -> bool {
        self.bars.is_empty() && !self.badge && self.reset_dot.is_none()
    }

    /// Image size in points.
    pub fn size(&self) -> (f32, f32) {
        let width = match self.reset_dot {
            Some(_) if !self.face && self.bars.is_empty() => DOT_SLOT,
            Some(_) if !self.face => self.base_width() + DOT_SLOT,
            _ => self.base_width(),
        };
        (width, HEIGHT)
    }

    fn base_width(&self) -> f32 {
        match (self.face, self.bars.len()) {
            (true, 0) => FACE,
            (true, n) => FACE + BAR_GAP + bar_width(n),
            // A title-only tray still needs an image: one point of nothing.
            (false, 0) => 1.0,
            (false, n) => bar_width(n),
        }
    }

    /// Layers in paint order: face, then each bar's track and fill, then the dots.
    pub fn layers(&self) -> Vec<Layer> {
        let mut layers = Vec::new();
        if self.face {
            layers.push(Layer {
                path: face_path(self.wink),
                paint: Paint::Foreground,
            });
        }

        let n = self.bars.len();
        if n > 0 {
            let w = bar_width(n);
            let spacing = if n > 2 { 1.5 } else { 2.5 };
            let base_h = if n == 1 { BAR_H_SINGLE } else { BAR_H_MULTI };
            let h = base_h.min((BAR_STACK_MAX - spacing * (n - 1) as f32) / n as f32);
            let stack = h * n as f32 + spacing * (n - 1) as f32;
            let x = if self.face { FACE + BAR_GAP } else { 0.0 };
            let mut y = (HEIGHT - stack) / 2.0;
            for bar in &self.bars {
                layers.push(Layer {
                    path: rounded_rect(x, y, w, h),
                    paint: Paint::Track,
                });
                if bar.fraction > 0.0 {
                    // A sliver still shows as a full pill rather than a speck.
                    let fill = (w * bar.fraction).max(h).min(w);
                    layers.push(Layer {
                        path: rounded_rect(x, y, fill, h),
                        paint: Paint::Color(bar.color),
                    });
                }
                y += h + spacing;
            }
        }

        if self.badge && self.face {
            let c = FACE - BADGE_INSET;
            layers.push(Layer {
                path: ellipse(pt(c, BADGE_INSET), BADGE_R, BADGE_R),
                paint: Paint::Color(BADGE),
            });
        }
        if let Some(dot) = self.reset_dot {
            let center = if self.face {
                pt(FACE - BADGE_INSET, HEIGHT - BADGE_INSET)
            } else {
                pt(self.size().0 - BADGE_R, HEIGHT / 2.0)
            };
            layers.push(Layer {
                path: ellipse(center, BADGE_R, BADGE_R),
                paint: Paint::Color(match dot {
                    ResetDot::New => RESET_NEW,
                    ResetDot::Seen => RESET_SEEN,
                }),
            });
        }
        layers
    }
}

fn bar_width(count: usize) -> f32 {
    if count == 1 {
        BAR_W_SINGLE
    } else {
        BAR_W_MULTI
    }
}

fn selected_providers(config: &TrayConfig) -> Vec<&str> {
    let providers: Vec<&str> = match config.bar_display {
        BarDisplay::Off => vec![],
        BarDisplay::Single => vec![config.bar_provider.as_str()],
        BarDisplay::Both => vec!["claude", "codex"],
        BarDisplay::Custom => config.bar_providers.iter().map(String::as_str).collect(),
    };
    let mut seen = std::collections::HashSet::new();
    providers
        .into_iter()
        // A saved selection may still name Antigravity, now part of Gemini.
        .map(|p| if p == "antigravity" { "gemini" } else { p })
        .filter(|p| seen.insert(*p))
        .collect()
}

/// Avatar view-box coordinates → points in the face box.
fn avatar(x: f32, y: f32) -> Point {
    let c = FACE / 2.0;
    pt(c + (x - 40.0) * UNIT, c + (y - 40.0) * UNIT)
}

/// Avatar coordinates around an eye centre, grown by [`EYE_GROW`].
fn eye_point(x: f32, y: f32, cx: f32, cy: f32) -> Point {
    avatar(cx + (x - cx) * EYE_GROW, cy + (y - cy) * EYE_GROW)
}

/// The right eye's outline, open, as in `avatar.svg`: a move then four cubics.
const RIGHT_EYE_OPEN: [(f32, f32); 13] = [
    (45.1, 33.0),
    (45.1, 29.85),
    (47.29, 27.3),
    (50.0, 27.3),
    (52.71, 27.3),
    (54.9, 29.85),
    (54.9, 33.0),
    (54.9, 36.15),
    (52.71, 38.7),
    (50.0, 38.7),
    (47.29, 38.7),
    (45.1, 36.15),
    (45.1, 33.0),
];
/// The same outline closed into the wink's smiling arc.
const RIGHT_EYE_WINK: [(f32, f32); 13] = [
    (44.4, 35.4),
    (44.6, 32.0),
    (47.0, 29.6),
    (50.0, 29.6),
    (53.0, 29.6),
    (55.4, 32.0),
    (55.6, 35.4),
    (54.6, 33.7),
    (52.6, 32.4),
    (50.0, 32.4),
    (47.4, 32.4),
    (45.4, 33.7),
    (44.4, 35.4),
];

fn face_path(wink: f32) -> Vec<Seg> {
    let c = FACE / 2.0;
    let mut path = ellipse(pt(c, c), DISC_R, DISC_R);

    // The left eye squints a little while the right one winks.
    let (lx, ly) = (30.0, 33.0 + 0.4 * wink);
    let (rx, ry) = (4.9, 5.7 * (1.0 - 0.18 * wink));
    path.extend(ellipse(
        avatar(lx, ly),
        rx * UNIT * EYE_GROW,
        ry * UNIT * EYE_GROW,
    ));

    let morph: Vec<Point> = RIGHT_EYE_OPEN
        .iter()
        .zip(RIGHT_EYE_WINK.iter())
        .map(|(&(ox, oy), &(wx, wy))| {
            eye_point(ox + (wx - ox) * wink, oy + (wy - oy) * wink, 50.0, 33.0)
        })
        .collect();
    path.push(Seg::Move(morph[0]));
    for &[c1, c2, to] in morph[1..].as_chunks::<3>().0 {
        path.push(Seg::Cubic(c1, c2, to));
    }
    path.push(Seg::Close);
    path
}

/// Cubic approximation of a quarter circle.
const KAPPA: f32 = 0.552_284_8;

fn ellipse(c: Point, rx: f32, ry: f32) -> Vec<Seg> {
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    vec![
        Seg::Move(pt(c.x + rx, c.y)),
        Seg::Cubic(
            pt(c.x + rx, c.y + ky),
            pt(c.x + kx, c.y + ry),
            pt(c.x, c.y + ry),
        ),
        Seg::Cubic(
            pt(c.x - kx, c.y + ry),
            pt(c.x - rx, c.y + ky),
            pt(c.x - rx, c.y),
        ),
        Seg::Cubic(
            pt(c.x - rx, c.y - ky),
            pt(c.x - kx, c.y - ry),
            pt(c.x, c.y - ry),
        ),
        Seg::Cubic(
            pt(c.x + kx, c.y - ry),
            pt(c.x + rx, c.y - ky),
            pt(c.x + rx, c.y),
        ),
        Seg::Close,
    ]
}

/// A pill: corner radius half the height (or width, if narrower).
fn rounded_rect(x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
    let r = (h / 2.0).min(w / 2.0);
    let k = r * (1.0 - KAPPA);
    let (x1, y1) = (x + w, y + h);
    vec![
        Seg::Move(pt(x + r, y)),
        Seg::Line(pt(x1 - r, y)),
        Seg::Cubic(pt(x1 - k, y), pt(x1, y + k), pt(x1, y + r)),
        Seg::Line(pt(x1, y1 - r)),
        Seg::Cubic(pt(x1, y1 - k), pt(x1 - k, y1), pt(x1 - r, y1)),
        Seg::Line(pt(x + r, y1)),
        Seg::Cubic(pt(x + k, y1), pt(x, y1 - k), pt(x, y1 - r)),
        Seg::Line(pt(x, y + r)),
        Seg::Cubic(pt(x, y + k), pt(x + k, y), pt(x + r, y)),
        Seg::Close,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn util(claude: Option<f64>, codex: Option<f64>) -> TrayUtilization {
        TrayUtilization {
            claude,
            codex,
            ..TrayUtilization::default()
        }
    }

    fn config(bar_display: BarDisplay) -> TrayConfig {
        TrayConfig {
            bar_display,
            ..TrayConfig::default()
        }
    }

    #[test]
    fn a_bare_face_is_a_template_image() {
        let scene = TrayScene::new(
            &config(BarDisplay::Off),
            util(Some(50.0), None),
            false,
            false,
        );
        assert!(scene.bars.is_empty());
        assert!(scene.is_template());
        assert_eq!(scene.size(), (FACE, HEIGHT));
        assert_eq!(scene.layers().len(), 1);
    }

    #[test]
    fn bars_wait_for_a_reading() {
        let scene = TrayScene::new(&config(BarDisplay::Both), util(None, None), false, false);
        assert!(scene.bars.is_empty());

        let scene = TrayScene::new(
            &config(BarDisplay::Both),
            util(Some(70.0), None),
            false,
            false,
        );
        assert_eq!(scene.bars.len(), 2);
        assert!((scene.bars[0].fraction - 0.7).abs() < 0.01);
        assert_eq!(scene.bars[1].fraction, 0.0, "missing reading draws empty");
        assert!(!scene.is_template());
        assert_eq!(scene.size().0, FACE + BAR_GAP + BAR_W_MULTI);
        // face, two tracks, one fill (the empty bar has none)
        assert_eq!(scene.layers().len(), 4);
    }

    #[test]
    fn custom_selection_keeps_order_color_and_dedupes_antigravity() {
        let mut config = config(BarDisplay::Custom);
        config.bar_providers = vec![
            "cursor".into(),
            "gemini".into(),
            "antigravity".into(),
            "claude".into(),
        ];
        let utilization = TrayUtilization {
            claude: Some(10.0),
            cursor: Some(130.0),
            ..TrayUtilization::default()
        };
        let scene = TrayScene::new(&config, utilization, false, false);
        assert_eq!(scene.bars.len(), 3);
        assert_eq!(scene.bars[0].color, CURSOR);
        assert_eq!(scene.bars[0].fraction, 1.0, "clamped");
        assert_eq!(scene.bars[1].color, GEMINI);
    }

    #[test]
    fn a_full_stack_fits_the_image() {
        let mut config = config(BarDisplay::Custom);
        config.bar_providers = ["claude", "codex", "cursor", "kimi", "gemini"]
            .map(String::from)
            .to_vec();
        for show_icon in [true, false] {
            config.show_icon = show_icon;
            let scene = TrayScene::new(&config, util(Some(50.0), Some(50.0)), true, false)
                .with_reset_dot(Some(ResetDot::New));
            assert_layers_fit(&scene);
        }
    }

    fn assert_layers_fit(scene: &TrayScene) {
        let (w, h) = scene.size();
        for layer in scene.layers() {
            for seg in layer.path {
                let points = match seg {
                    Seg::Move(p) | Seg::Line(p) => vec![p],
                    Seg::Cubic(a, b, c) => vec![a, b, c],
                    Seg::Close => vec![],
                };
                for p in points {
                    assert!(
                        (0.0..=w).contains(&p.x) && (0.0..=h).contains(&p.y),
                        "{p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_sub_pixel_change_leaves_the_scene_equal() {
        let at = |v| TrayScene::new(&config(BarDisplay::Both), util(Some(v), None), false, false);
        assert_eq!(at(50.0), at(50.4), "under a pixel: no repaint");
        assert_ne!(at(50.0), at(53.0), "a visible change repaints");
    }

    #[test]
    fn a_hidden_face_leaves_the_bars_or_the_title_alone() {
        let hidden = TrayConfig {
            show_icon: false,
            ..config(BarDisplay::Both)
        };
        let bars = TrayScene::new(&hidden, util(Some(50.0), None), true, false);
        assert!(!bars.face && !bars.badge);
        assert_eq!(bars.size().0, BAR_W_MULTI);

        let no_bars = TrayConfig {
            show_icon: false,
            ..config(BarDisplay::Off)
        };
        // Beside a title the icon may be empty; with nothing else, the face stays.
        let titled = TrayScene::new(&no_bars, util(None, None), false, true);
        assert!(!titled.face && titled.layers().is_empty());
        assert!(TrayScene::new(&no_bars, util(None, None), false, false).face);
    }

    #[test]
    fn the_badge_makes_it_colored() {
        let scene = TrayScene::new(&config(BarDisplay::Off), util(None, None), true, false);
        assert!(!scene.is_template());
        assert_eq!(scene.layers().last().unwrap().paint, Paint::Color(BADGE));
    }

    #[test]
    fn the_reset_dot_shows_with_or_without_the_face() {
        let scene = |config: &TrayConfig, dot| {
            TrayScene::new(config, util(None, None), false, true).with_reset_dot(dot)
        };
        let last = |scene: &TrayScene| scene.layers().last().map(|layer| layer.paint);
        let face = config(BarDisplay::Off);
        let red = scene(&face, Some(ResetDot::New));
        assert!(!red.is_template());
        assert_eq!(last(&red), Some(Paint::Color(RESET_NEW)));
        assert_eq!(red.size(), (FACE, HEIGHT), "it sits on the face");
        assert_eq!(
            last(&scene(&face, Some(ResetDot::Seen))),
            Some(Paint::Color(RESET_SEEN))
        );

        let title_only = TrayConfig {
            show_icon: false,
            ..face
        };
        let red = scene(&title_only, Some(ResetDot::New));
        assert_eq!(last(&red), Some(Paint::Color(RESET_NEW)));
        assert_layers_fit(&red);
        assert_eq!(scene(&title_only, None).size().0, 1.0);
    }

    #[test]
    fn the_wink_morphs_only_the_eyes() {
        let open = face_path(0.0);
        let shut = face_path(1.0);
        assert_eq!(open.len(), shut.len());
        assert_eq!(open[..6], shut[..6], "disc unchanged");
        assert_ne!(open[12..], shut[12..], "right eye moved");
        let half = TrayScene::default().with_wink(3.0);
        assert_eq!(half.wink, 1.0);
    }
}
