//! Pictures in the terminal: a field of dots while one is being made, then the picture itself.

use crate::style::{accent, clean, dim, fit};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long a picture takes to come out of the dots.
pub const REVEAL: Duration = Duration::from_millis(700);
const LONGEST: u32 = 160;

/// A small copy of a picture. Transparent parts stay the colour of the terminal.
#[derive(Clone)]
pub struct Picture(image::RgbaImage);

impl Picture {
    /// None when the bytes are not a picture that can be shown.
    pub fn read(bytes: &[u8]) -> Option<Picture> {
        let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
        let mut limits = image::Limits::default();
        (limits.max_image_width, limits.max_image_height) = (Some(12_000), Some(12_000));
        limits.max_alloc = Some(400 << 20);
        r.limits(limits);
        let full = r.decode().ok()?;
        let small =
            if full.width().max(full.height()) > LONGEST { full.thumbnail(LONGEST, LONGEST) } else { full };
        Some(Picture(small.into_rgba8()))
    }

    pub fn shape(&self) -> f64 {
        self.0.width() as f64 / self.0.height().max(1) as f64
    }

    /// Each character shows two pixels, one above the other. With `shown` below 1 the rest is still dots.
    pub fn lines(&self, (cols, rows): (usize, usize), shown: f64, time: f64) -> Vec<String> {
        let small = image::imageops::thumbnail(&self.0, cols as u32, rows as u32 * 2);
        let pixel = |x: usize, y: usize| {
            let p = small.get_pixel(x as u32, y as u32).0;
            (p[3] > 127).then(|| colour([p[0], p[1], p[2]], x, y))
        };
        let dots = |x, y| dot(x, y, cols, rows, time);
        let line = |y: usize| {
            let mut out = String::new();
            for x in 0..cols {
                if noise(x, y) >= shown {
                    out += &dots(x, y);
                    continue;
                }
                match (pixel(x, y * 2), pixel(x, y * 2 + 1)) {
                    (Some(a), Some(b)) => out += &format!("\x1b[38;{a};48;{b}m▀\x1b[0m"),
                    (Some(a), None) => out += &format!("\x1b[38;{a}m▀\x1b[0m"),
                    (None, Some(b)) => out += &format!("\x1b[38;{b}m▄\x1b[0m"),
                    (None, None) => out.push(' '),
                }
            }
            out
        };
        (0..rows).map(line).collect()
    }
}

/// Characters for a picture of this shape (width / height) that fit in the given space.
pub fn room(shape: f64, cols: usize, rows: usize) -> (usize, usize) {
    let shape = shape.clamp(0.25, 4.0);
    let (max_w, max_h) = (cols.saturating_sub(4).clamp(8, 56) as f64, (rows / 2).clamp(4, 14) as f64);
    // A character is about twice as high as it is wide.
    let h = max_h.min(max_w / shape / 2.0);
    (((h * 2.0 * shape).round() as usize).max(2), (h.round() as usize).max(1))
}

/// A cluster of bright dots that wanders over a quiet grid.
pub fn field((cols, rows): (usize, usize), time: f64) -> Vec<String> {
    (0..rows).map(|y| (0..cols).map(|x| dot(x, y, cols, rows, time)).collect()).collect()
}

fn dot(x: usize, y: usize, cols: usize, rows: usize, time: f64) -> String {
    if x % 2 == 1 {
        return " ".into();
    }
    // Rows count double, so that the cluster is round.
    let (w, h) = (cols as f64, rows as f64 * 2.0);
    let (cx, cy) = (w * (0.5 + 0.28 * (time * 1.3).sin()), h * (0.5 + 0.24 * (time * 1.7).cos()));
    let away = (x as f64 - cx).hypot(y as f64 * 2.0 + 1.0 - cy) / (w.min(h) * 0.5);
    match 1.0 - away {
        n if n > 0.62 => accent("●"),
        n if n > 0.3 => accent("•"),
        n if n > 0.0 => accent("·"),
        _ => dim("·"),
    }
}

/// The same place always gets the same number from 0 to 1.
fn noise(x: usize, y: usize) -> f64 {
    let n = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) % 1000) as f64 / 1000.0
}

fn colour([r, g, b]: [u8; 3], x: usize, y: usize) -> String {
    static FULL: OnceLock<bool> = OnceLock::new();
    let full = *FULL.get_or_init(|| {
        let has = |k: &str, any: &[&str]| std::env::var(k).is_ok_and(|v| any.iter().any(|a| v.contains(a)));
        has("COLORTERM", &["truecolor", "24bit"])
            || has("TERM_PROGRAM", &["iTerm", "vscode", "WezTerm", "ghostty"])
            || has("TERM", &["kitty", "ghostty", "direct"])
    });
    if full { format!("2;{r};{g};{b}") } else { format!("5;{}", nearest([r, g, b], x, y)) }
}

/// The closest of the 216 fixed colours; neighbours lean different ways, which hides the steps.
fn nearest(c: [u8; 3], x: usize, y: usize) -> u8 {
    const LEAN: [[f64; 2]; 2] = [[-0.25, 0.25], [0.12, -0.12]];
    let step = |v: u8| {
        // The levels are 0, 95, 135, 175, 215, 255.
        let v = v as f64;
        let at = if v < 95.0 { v / 95.0 } else { 1.0 + (v - 95.0) / 40.0 };
        (at + LEAN[y % 2][x % 2]).round().clamp(0.0, 5.0) as u8
    };
    16 + 36 * step(c[0]) + 6 * step(c[1]) + step(c[2])
}

/// The line below a picture that is being made.
pub fn caption(what: &str, note: &str, seconds: u64) -> String {
    let doing = if note.starts_with("queued") { "Waiting to start" } else { what };
    format!("{} {}", clean(doing), dim(&format!("· {seconds}s")))
}

/// The moving picture for commands that run outside the app. Draws on stderr.
pub struct Live {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<usize>>,
    size: (usize, usize),
    since: Instant,
}

fn redraw(lines: &[String], drawn: usize) {
    let up = if drawn > 0 { format!("\x1b[{drawn}A") } else { String::new() };
    let text: String = lines.iter().map(|l| format!("  {l}\x1b[K\n")).collect();
    // The two marks let the terminal show each frame at once.
    eprint!("\x1b[?2026h{up}\r{text}\x1b[J\x1b[?2026l");
    let _ = std::io::stderr().flush();
}

impl Live {
    pub fn start(what: &'static str, prompt: &str, shape: f64, label: &str) -> Live {
        let (cols, rows) = crossterm::terminal::size().map_or((80, 24), |(c, r)| (c as usize, r as usize));
        let size = room(shape, cols, rows);
        let about = fit(&dim(&clean(&format!("{label}  “{}”", prompt.replace('\n', " ")))), cols - 4);
        let (stop, since) = (Arc::new(AtomicBool::new(false)), Instant::now());
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut drawn = 0;
            while !flag.load(Ordering::Relaxed) {
                let mut lines = field(size, since.elapsed().as_secs_f64());
                lines.push(String::new());
                lines.push(caption(what, "", since.elapsed().as_secs()));
                lines.push(about.clone());
                redraw(&lines, drawn);
                drawn = lines.len();
                std::thread::sleep(Duration::from_millis(60));
            }
            drawn
        });
        Live { stop, thread: Some(thread), size, since }
    }

    /// Ends with the picture, or with nothing.
    pub fn finish(mut self, picture: Option<Picture>) {
        self.stop.store(true, Ordering::Relaxed);
        let mut drawn = self.thread.take().and_then(|t| t.join().ok()).unwrap_or(0);
        if let Some(p) = picture {
            let from = Instant::now();
            loop {
                let shown = from.elapsed().as_secs_f64() / REVEAL.as_secs_f64();
                let lines = p.lines(self.size, shown, self.since.elapsed().as_secs_f64());
                redraw(&lines, drawn);
                drawn = lines.len();
                if shown >= 1.0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        redraw(&[], drawn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::width;

    fn sample(w: u32, h: u32) -> Vec<u8> {
        let i = image::RgbaImage::from_fn(w, h, |x, _| {
            image::Rgba([200, 30, 30, if x < w / 2 { 255 } else { 0 }])
        });
        let mut out = std::io::Cursor::new(vec![]);
        i.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn pictures_keep_their_shape_and_size() {
        assert_eq!(room(1.0, 120, 40), (28, 14));
        assert_eq!(room(16.0 / 9.0, 120, 40), (50, 14));
        assert_eq!(room(1.0, 20, 40), (16, 8));
        let p = Picture::read(&sample(400, 200)).unwrap();
        assert_eq!(p.shape(), 2.0);
        for shown in [0.0, 0.5, 1.0] {
            let l = p.lines((20, 5), shown, 0.0);
            assert_eq!(l.len(), 5);
            assert!(l.iter().all(|l| width(l) == 20));
        }
        // The left half is painted, the see-through half is left alone.
        let l = p.lines((20, 5), 1.0, 0.0);
        assert_eq!((l[0].matches('▀').count(), l[0].ends_with("          ")), (10, true));
        assert!(field((20, 5), 3.0).iter().all(|l| width(l) == 20));
        assert!(Picture::read(b"not a picture").is_none());
        assert_eq!(nearest([255, 255, 255], 0, 0), 231);
        assert_eq!(nearest([0, 0, 0], 0, 1), 16);
    }
}
