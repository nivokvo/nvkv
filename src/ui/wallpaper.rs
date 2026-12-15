//! The accent follows the desktop picture: its strongest hue, at one even
//! strength. A grey picture turns the theme grey too; one we cannot read
//! leaves the theme's own.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::App;

/// What a desktop picture gave, or `NONE`.
static ACCENT: AtomicU32 = AtomicU32::new(NONE);
const NONE: u32 = u32::MAX;
/// A picture we could read but that carries no colour: black and white. // 1215:grey
const GREY: u32 = 4000;
/// How colourful a picture must be, as the mean of saturation times value.
const COLOURFUL: f32 = 0.03;
const EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The accent as it is painted, or `NONE` while the theme's own is in use.
static SHOWN: AtomicU32 = AtomicU32::new(NONE);

/// `soft`: новый вид берёт тон прототипа (#d93a5e у розовых обоев), а не кричащий. // 1205d:app
pub(crate) fn accent(own: u32, dark: bool, soft: bool) -> u32 {
    match ACCENT.load(Ordering::Relaxed) {
        NONE => own,
        // Light grey on dark, graphite on light: the window's ink, softened. // 1215:grey
        GREY => hex(gpui::hsla(0., 0., if dark { 0.82 } else { 0.24 }, 1.)),
        hue => tone(hue as f32 / 3600., dark, soft),
    }
}

pub(crate) fn found() -> bool {
    ACCENT.load(Ordering::Relaxed) != NONE
}

/// The picture is black and white, so the theme drops its own tint. // 1215:grey
pub(crate) fn grey() -> bool {
    ACCENT.load(Ordering::Relaxed) == GREY
}

pub(crate) fn note_shown(accent: u32) {
    SHOWN.store(if found() { accent } else { NONE }, Ordering::Relaxed);
}

/// Claude Code's own blue, in its light and its dark theme. It sends the
/// colour itself, so no palette reaches it.
const CLAUDE: [(u8, u8, u8); 2] = [(87, 105, 247), (177, 185, 249)];

/// The accent in place of Claude's blue.
pub(crate) fn instead_of(r: u8, g: u8, b: u8) -> Option<(u8, u8, u8)> {
    if !CLAUDE.contains(&(r, g, b)) {
        return None;
    }
    match SHOWN.load(Ordering::Relaxed) {
        NONE => None,
        c => Some(((c >> 16) as u8, (c >> 8) as u8, c as u8)),
    }
}

fn tone(hue: f32, dark: bool, soft: bool) -> u32 {
    let (s, l) = match (dark, soft) {
        (true, _) => (0.85, 0.68),
        (false, true) => (0.68, 0.54),
        (false, false) => (0.85, 0.53),
    };
    hex(gpui::hsla(hue, s, l, 1.))
}

pub(crate) fn hex(c: gpui::Hsla) -> u32 {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u32;
    byte(c.r) << 16 | byte(c.g) << 8 | byte(c.b)
}

/// The hue that carries the most colour, in tenths of a degree.
fn hue(pixels: impl Iterator<Item = [u8; 3]>) -> Option<u32> {
    const BINS: usize = 24;
    let mut weight = [0f32; BINS];
    // Each bin keeps its mean as a vector, so red does not average to cyan.
    let mut sum = [(0f32, 0f32); BINS];
    let mut count = 0f32;
    for [r, g, b] in pixels {
        count += 1.;
        let [r, g, b] = [r, g, b].map(|v| v as f32 / 255.);
        let max = r.max(g).max(b);
        let chroma = max - r.min(g).min(b);
        if chroma < 0.02 {
            continue;
        }
        let sixth = if max == r {
            ((g - b) / chroma).rem_euclid(6.)
        } else if max == g {
            (b - r) / chroma + 2.
        } else {
            (r - g) / chroma + 4.
        };
        let turn = sixth / 6.;
        let bin = (turn * BINS as f32) as usize % BINS;
        // Saturation times value is the chroma itself.
        weight[bin] += chroma;
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        sum[bin].0 += cos * chroma;
        sum[bin].1 += sin * chroma;
    }
    if count == 0. || weight.iter().sum::<f32>() / count < COLOURFUL {
        return None;
    }
    let near =
        |i: usize| weight[(i + BINS - 1) % BINS] / 2. + weight[i] + weight[(i + 1) % BINS] / 2.;
    let best = (0..BINS).max_by(|a, b| near(*a).total_cmp(&near(*b)))?;
    let turn = sum[best].1.atan2(sum[best].0) / std::f32::consts::TAU;
    Some((turn.rem_euclid(1.) * 3600.) as u32 % 3600)
}

/// The pixels of an uncompressed 24 or 32 bit BMP, which is what sips writes.
fn bmp(data: &[u8]) -> Option<Vec<[u8; 3]>> {
    let int = |at: usize| Some(i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let (start, width, height) = (
        int(10)? as usize,
        int(18)? as usize,
        int(22)?.unsigned_abs() as usize,
    );
    let step = *data.get(28)? as usize / 8;
    if step < 3 || width > 512 || height > 512 {
        return None;
    }
    let row = (width * step).div_ceil(4) * 4;
    let mut out = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let at = start + y * row + x * step;
            let p = data.get(at..at + 3)?;
            out.push([p[2], p[1], p[0]]);
        }
    }
    Some(out)
}

#[cfg(target_os = "macos")]
fn picture() -> Option<std::path::PathBuf> {
    let screen = objc2_app_kit::NSScreen::mainScreen(objc2::MainThreadMarker::new()?)?;
    let url = objc2_app_kit::NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&screen)?;
    let path = std::path::PathBuf::from(url.path()?.to_string());
    // Opening these would raise the system's permission window.
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let guarded = ["Desktop", "Documents", "Downloads"];
    (!guarded.iter().any(|d| path.starts_with(home.join(d)))).then_some(path)
}

#[cfg(target_os = "macos")]
fn read(path: &std::path::Path) -> Option<u32> {
    let out = std::env::temp_dir().join(format!("nvkv-wallpaper-{}.bmp", std::process::id()));
    let done = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "bmp", "-Z", "48"])
        .arg(path)
        .arg("--out")
        .arg(&out)
        .output()
        .ok()?;
    let data = done
        .status
        .success()
        .then(|| std::fs::read(&out).ok())
        .flatten();
    let _ = std::fs::remove_file(&out);
    let pixels = bmp(&data?)?;
    Some(hue(pixels.into_iter()).unwrap_or(GREY)) // 1215:grey
}

#[cfg(target_os = "macos")]
pub(crate) fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut seen = None;
        loop {
            let path = cx.update(|_| picture());
            // The system redraws a dynamic picture into the same file.
            let now = path.map(|p| (p.metadata().and_then(|m| m.modified()).ok(), p));
            if now != seen {
                seen = now.clone();
                let found = cx
                    .background_executor()
                    .spawn(async move { now.and_then(|(_, p)| read(&p)) })
                    .await
                    .unwrap_or(NONE);
                if ACCENT.swap(found, Ordering::Relaxed) != found {
                    cx.update(|cx| {
                        crate::ui::theme::apply_theme(None, cx);
                        cx.refresh_windows();
                    });
                }
            }
            cx.background_executor().timer(EVERY).await;
        }
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn watch(_: &mut App) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strongest_hue_wins_and_grey_gives_none() {
        let grey = std::iter::repeat_n([120, 121, 120], 100);
        assert_eq!(hue(grey.clone()), None);
        let blue = std::iter::repeat_n([20, 60, 220], 40);
        let found = hue(grey.clone().chain(blue)).unwrap();
        assert!((2200..2400).contains(&found), "{found}");
        // Reds on both sides of zero are one colour.
        let reds =
            std::iter::repeat_n([220, 20, 30], 50).chain(std::iter::repeat_n([220, 30, 20], 50));
        let found = hue(reds).unwrap();
        assert!(!(100..3500).contains(&found), "{found}");
        assert_eq!(hue(std::iter::empty()), None);
    }

    #[test]
    fn a_grey_picture_gives_a_grey_accent() { // 1215:grey
        ACCENT.store(GREY, Ordering::Relaxed);
        let c = accent(0x89b4fa, true, false);
        ACCENT.store(NONE, Ordering::Relaxed);
        let (r, g, b) = (c >> 16 & 255, c >> 8 & 255, c & 255);
        assert!(r == g && g == b && r > 180, "{c:06x}");
    }

    #[test]
    fn a_bmp_is_read_and_a_broken_one_refused() {
        let mut data = vec![0u8; 54];
        data[10] = 54;
        data[18] = 1;
        data[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        data[28] = 24;
        data.extend([1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(bmp(&data), Some(vec![[3, 2, 1], [6, 5, 4]]));
        assert_eq!(bmp(&data[..58]), None);
        assert_eq!(bmp(&[]), None);
    }

    #[test]
    #[ignore = "reads the picture named in NVKV_PICTURE"]
    fn this_picture() {
        let path = std::env::var("NVKV_PICTURE").unwrap();
        let found = read(std::path::Path::new(&path));
        println!(
            "HUE {found:?} {:06x}",
            found.map_or(0, |h| tone(h as f32 / 3600., false, false))
        );
    }

    #[test]
    fn without_a_picture_the_theme_keeps_its_own() {
        assert_eq!(accent(0x1f6bf0, false, false), 0x1f6bf0);
        assert_eq!(tone(0., false, false) >> 16, 0xed);
    }
}
