//! Turns a [`TrayScene`] into RGBA pixels for trays that take a bitmap
//! (Windows, Linux). macOS draws the same scene natively instead.
//!
//! A small anti-aliased scanline filler: paths are flattened to polygons, each
//! pixel row is sampled at [`SUB_ROWS`] heights, and every even-odd span adds
//! its exact horizontal coverage. That is enough for a few dozen edges at
//! tray size, with no dependency.

use super::scene::{Paint, Point, Seg, TrayScene};

/// Pixels per point. Trays scale the bitmap down to their own icon size.
pub const SCALE: f32 = 2.0;
const SUB_ROWS: usize = 5;
/// Line segments per cubic; plenty at a few pixels of radius.
const CUBIC_STEPS: usize = 10;

/// Straight-alpha RGBA, plus its width and height in pixels.
pub struct Bitmap {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// `dark`: the tray behind the icon is dark, so the face is drawn white.
pub fn rasterize(scene: &TrayScene, dark: bool) -> Bitmap {
    let (w_pt, h_pt) = scene.size();
    let width = (w_pt * SCALE).ceil() as u32;
    let height = (h_pt * SCALE).ceil() as u32;
    let mut canvas = vec![[0f32; 4]; (width * height) as usize];
    let mut coverage = vec![0f32; (width * height) as usize];

    for layer in scene.layers() {
        let (rgb, alpha) = match layer.paint {
            Paint::Foreground if dark => ([1.0; 3], 1.0),
            Paint::Foreground => ([0.0; 3], 1.0),
            Paint::Track if dark => ([1.0; 3], 0.2),
            Paint::Track => ([0.0; 3], 0.16),
            Paint::Color(c) => (
                [c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0],
                1.0,
            ),
        };
        coverage.fill(0.0);
        fill_even_odd(&flatten(&layer.path), width, height, &mut coverage);
        for (dst, &cov) in canvas.iter_mut().zip(&coverage) {
            let a = (cov.min(1.0)) * alpha;
            if a <= 0.0 {
                continue;
            }
            // Source-over, premultiplied.
            for i in 0..3 {
                dst[i] = rgb[i] * a + dst[i] * (1.0 - a);
            }
            dst[3] = a + dst[3] * (1.0 - a);
        }
    }

    let rgba = canvas
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let un = |v: f32| {
                if a > 0.0 {
                    (v / a * 255.0).round().clamp(0.0, 255.0) as u8
                } else {
                    0
                }
            };
            [un(r), un(g), un(b), (a * 255.0).round() as u8]
        })
        .collect();
    Bitmap {
        rgba,
        width,
        height,
    }
}

/// Paths → closed polygons in pixels.
fn flatten(path: &[Seg]) -> Vec<Vec<Point>> {
    let px = |p: Point| Point {
        x: p.x * SCALE,
        y: p.y * SCALE,
    };
    let mut polygons = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    for seg in path {
        match *seg {
            Seg::Move(p) => {
                if current.len() > 2 {
                    polygons.push(std::mem::take(&mut current));
                }
                current = vec![px(p)];
            }
            Seg::Line(p) => current.push(px(p)),
            Seg::Cubic(c1, c2, end) => {
                let p0 = *current.last().unwrap_or(&px(end));
                let (c1, c2, end) = (px(c1), px(c2), px(end));
                for step in 1..=CUBIC_STEPS {
                    let t = step as f32 / CUBIC_STEPS as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    current.push(Point {
                        x: a * p0.x + b * c1.x + c * c2.x + d * end.x,
                        y: a * p0.y + b * c1.y + c * c2.y + d * end.y,
                    });
                }
            }
            Seg::Close => {
                if current.len() > 2 {
                    polygons.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if current.len() > 2 {
        polygons.push(current);
    }
    polygons
}

/// Add each pixel's covered fraction (0..=1) of the polygons, even-odd.
fn fill_even_odd(polygons: &[Vec<Point>], width: u32, height: u32, out: &mut [f32]) {
    let weight = 1.0 / SUB_ROWS as f32;
    let mut crossings: Vec<f32> = Vec::new();
    for row in 0..height as usize {
        for sub in 0..SUB_ROWS {
            let y = row as f32 + (sub as f32 + 0.5) * weight;
            crossings.clear();
            for polygon in polygons {
                for (i, a) in polygon.iter().enumerate() {
                    let b = polygon[(i + 1) % polygon.len()];
                    if (a.y <= y) != (b.y <= y) {
                        crossings.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                    }
                }
            }
            crossings.sort_by(f32::total_cmp);
            let line = &mut out[row * width as usize..(row + 1) * width as usize];
            for &[x0, x1] in crossings.as_chunks::<2>().0 {
                add_span(line, x0, x1, weight);
            }
        }
    }
}

/// Exact horizontal coverage of `[x0, x1)` on one sample row.
fn add_span(line: &mut [f32], x0: f32, x1: f32, weight: f32) {
    let w = line.len() as f32;
    let (x0, x1) = (x0.clamp(0.0, w), x1.clamp(0.0, w));
    if x1 <= x0 {
        return;
    }
    let (i0, i1) = (x0 as usize, x1 as usize);
    if i0 == i1 {
        line[i0] += (x1 - x0) * weight;
        return;
    }
    line[i0] += (i0 as f32 + 1.0 - x0) * weight;
    for cell in &mut line[i0 + 1..i1] {
        *cell += weight;
    }
    if i1 < line.len() {
        line[i1] += (x1 - i1 as f32) * weight;
    }
}

/// Whether the tray behind the icon is dark. The tray is system-owned and
/// does not follow the app's own light/dark choice.
#[cfg(target_os = "windows")]
pub fn tray_is_dark() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::*;

    let mut hkey = HKEY::default();
    let subkey = w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey) }.is_ok() {
        let mut data: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let is_dark = unsafe {
            RegQueryValueExW(
                hkey,
                w!("SystemUsesLightTheme"),
                None,
                None,
                Some(std::ptr::from_mut(&mut data).cast()),
                Some(&mut size),
            )
        }
        .is_ok()
            && data == 0;
        let _ = unsafe { RegCloseKey(hkey) };
        return is_dark;
    }
    true
}

#[cfg(not(target_os = "windows"))]
#[cfg_attr(test, allow(dead_code))]
pub fn tray_is_dark() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::super::scene::{Bar, Rgb};
    use super::*;

    fn pixel(bitmap: &Bitmap, x_pt: f32, y_pt: f32) -> [u8; 4] {
        let (x, y) = ((x_pt * SCALE) as u32, (y_pt * SCALE) as u32);
        let i = ((y * bitmap.width + x) * 4) as usize;
        bitmap.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_face_is_a_disc_with_eye_holes() {
        let bitmap = rasterize(&TrayScene::default(), true);
        assert_eq!((bitmap.width, bitmap.height), (36, 36));
        assert_eq!(bitmap.rgba.len(), 36 * 36 * 4);
        assert_eq!(pixel(&bitmap, 9.0, 13.0), [255, 255, 255, 255], "disc");
        assert_eq!(pixel(&bitmap, 0.2, 0.2)[3], 0, "outside");
        // Left eye centre, avatar (30, 33) → about (6.6, 7.3) pt.
        assert_eq!(pixel(&bitmap, 6.6, 7.3)[3], 0, "eye hole");
    }

    #[test]
    fn edges_are_anti_aliased() {
        let bitmap = rasterize(&TrayScene::default(), false);
        let partial = bitmap
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0 && p[3] < 255)
            .count();
        assert!(partial > 20, "only {partial} partial pixels");
        assert_eq!(pixel(&bitmap, 9.0, 13.0), [0, 0, 0, 255], "black on light");
    }

    #[test]
    fn bars_draw_track_and_fill() {
        let scene = TrayScene {
            bars: vec![Bar {
                fraction: 0.5,
                color: Rgb(196, 112, 75),
            }],
            ..TrayScene::default()
        };
        let bitmap = rasterize(&scene, true);
        let (w, _) = scene.size();
        let x0 = 18.0 + 3.5;
        assert_eq!(pixel(&bitmap, x0 + 4.0, 9.0), [196, 112, 75, 255], "fill");
        let track = pixel(&bitmap, w - 4.0, 9.0);
        assert_eq!(track[0], 255);
        assert!((45..=56).contains(&track[3]), "track alpha {}", track[3]);
    }

    #[test]
    fn the_wink_closes_the_right_eye_hole() {
        // Right eye's lower half, avatar (50, 37) → about (11.4, 8.2) pt.
        let open = rasterize(&TrayScene::default(), true);
        let shut = rasterize(&TrayScene::default().with_wink(1.0), true);
        assert_eq!(pixel(&open, 11.4, 8.3)[3], 0);
        assert_eq!(pixel(&shut, 11.4, 8.3)[3], 255);
    }
}
