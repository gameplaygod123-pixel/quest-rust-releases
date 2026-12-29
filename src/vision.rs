use crate::frame::Frame;
use anyhow::{Context, Result};
use libloading::os::windows::Library;
use std::{
    collections::HashMap,
    ffi::{c_char, CStr},
    path::Path,
    ptr::null_mut,
};

pub type Point = (i32, i32);
pub type Region = (i32, i32, i32, i32);

type Init = unsafe extern "C" fn(*mut c_char, usize) -> i32;
type Match = unsafe extern "C" fn(
    *const u8,
    i32,
    i32,
    usize,
    *const u8,
    i32,
    i32,
    i32,
    *mut f32,
    usize,
    *mut f32,
    *mut i32,
    *mut i32,
) -> i32;

type Convert = unsafe extern "C" fn(*const u8, i32, i32, i32, *mut u8) -> i32;
type Resize = unsafe extern "C" fn(*const u8, i32, i32, i32, *mut u8, i32, i32, i32) -> i32;
type Blobs = unsafe extern "C" fn(*const u8, i32, i32, i32, i32, *mut Blob, i32) -> i32;
type Decode = unsafe extern "C" fn(*const u8, usize, *mut i32, *mut i32, *mut u8, usize) -> i32;
type Grid = unsafe extern "C" fn(*mut u8, i32, i32) -> i32;
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Blob {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub area: f64,
}
impl Blob {
    pub fn center(self) -> Point {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn region(self) -> Region {
        (self.y, self.y + self.h, self.x, self.x + self.w)
    }
}
struct OpenCv {
    convert: Convert,
    resize: Resize,
    blobs: Blobs,
    decode: Decode,
    grid: Grid,
    _library: Library,
    match_template: Match,
    info: String,
}

impl OpenCv {
    fn load(runtime: &Path) -> Result<Self> {
        let path = runtime
            .join("quest_opencv.dll")
            .canonicalize()
            .context("ไม่พบ OpenCV runtime — เปิด BUILD_VISION.bat หรือตรวจโฟลเดอร์ runtime")?;
        // Resolve the OpenCV dependency beside the bridge, independent of the working directory.
        let library = unsafe { Library::load_with_flags(&path, 0x100 | 0x1000) }
            .with_context(|| format!("โหลด OpenCV runtime ไม่สำเร็จ {}", path.display()))?;
        let init: Init = unsafe { *library.get(b"gs_cv_init\0")? };
        let match_template: Match = unsafe { *library.get(b"gs_cv_match\0")? };
        let convert: Convert = unsafe { *library.get(b"gs_cv_convert\0")? };
        let resize: Resize = unsafe { *library.get(b"gs_cv_resize\0")? };
        let blobs: Blobs = unsafe { *library.get(b"gs_cv_blobs\0")? };
        let decode: Decode = unsafe { *library.get(b"gs_cv_decode\0")? };
        let grid: Grid = unsafe { *library.get(b"gs_cv_grid\0")? };
        let mut info = vec![0u8; 512];
        let status = unsafe { init(info.as_mut_ptr().cast(), info.len()) };
        let info = CStr::from_bytes_until_nul(&info)?
            .to_string_lossy()
            .into_owned();
        anyhow::ensure!(
            status == 1,
            "OpenCV Intel IPP ไม่พร้อม (status {status}): {info}"
        );
        Ok(Self {
            _library: library,
            convert,
            resize,
            blobs,
            decode,
            grid,
            match_template,
            info,
        })
    }

    fn invoke(&self, search: &Search<'_>, gray: bool, output: Output<'_>) -> Option<()> {
        let (scores, count, best_score, best_x, best_y) = match output {
            Output::Map(values) => (
                values.as_mut_ptr(),
                values.len(),
                null_mut(),
                null_mut(),
                null_mut(),
            ),
            Output::Best(best) => (
                null_mut(),
                0,
                &mut best.score as *mut f32,
                &mut best.x as *mut i32,
                &mut best.y as *mut i32,
            ),
        };
        // The source slice and pattern were validated, and the DLL is retained by self.
        let status = unsafe {
            (self.match_template)(
                search.source.as_ptr(),
                search.width as i32,
                search.height as i32,
                search.stride,
                search.template.bgr.as_ptr(),
                search.template.width as i32,
                search.template.height as i32,
                i32::from(gray),
                scores,
                count,
                best_score,
                best_x,
                best_y,
            )
        };
        if status != 0 {
            eprintln!("[Vision] OpenCV matchTemplate failed: {status}");
            return None;
        }
        Some(())
    }

    fn best(
        &self,
        image: &Frame,
        template: &Frame,
        region: Region,
        gray: bool,
    ) -> Option<(f32, Point)> {
        let search = Search::new(image, template, region)?;
        let mut best = BestMatch {
            score: 0.0,
            x: 0,
            y: 0,
        };
        self.invoke(&search, gray, Output::Best(&mut best))?;
        let point = (
            search.x0 as i32 + best.x + template.width as i32 / 2,
            search.y0 as i32 + best.y + template.height as i32 / 2,
        );
        Some((best.score, point))
    }

    fn map(&self, image: &Frame, template: &Frame, region: Region, gray: bool) -> Option<Scores> {
        let search = Search::new(image, template, region)?;
        let mut values = vec![0.0; search.result_width.checked_mul(search.result_height)?];
        self.invoke(&search, gray, Output::Map(&mut values))?;
        Some(Scores {
            values,
            width: search.result_width,
            x0: search.x0,
            y0: search.y0,
            tw: template.width as usize,
            th: template.height as usize,
        })
    }
}

struct Search<'a> {
    source: &'a [u8],
    stride: usize,
    template: &'a Frame,
    x0: usize,
    y0: usize,
    width: usize,
    height: usize,
    result_width: usize,
    result_height: usize,
}
impl<'a> Search<'a> {
    fn new(image: &'a Frame, template: &'a Frame, region: Region) -> Option<Self> {
        fn valid(frame: &Frame) -> Option<()> {
            i32::try_from(frame.width).ok()?;
            i32::try_from(frame.height).ok()?;
            let bytes = (frame.width as usize)
                .checked_mul(frame.height as usize)?
                .checked_mul(3)?;
            (frame.width > 0 && frame.height > 0 && frame.bgr.len() == bytes).then_some(())
        }
        valid(image)?;
        valid(template)?;
        let (y0, y2, x0, x2) = bounds(image, region);
        let width = x2.checked_sub(x0)?;
        let height = y2.checked_sub(y0)?;
        let result_width = width.checked_sub(template.width as usize)? + 1;
        let result_height = height.checked_sub(template.height as usize)? + 1;
        let stride = (image.width as usize).checked_mul(3)?;
        let offset = y0.checked_mul(stride)?.checked_add(x0.checked_mul(3)?)?;
        Some(Self {
            source: image.bgr.get(offset..)?,
            stride,
            template,
            x0,
            y0,
            width,
            height,
            result_width,
            result_height,
        })
    }
}

struct BestMatch {
    score: f32,
    x: i32,
    y: i32,
}
enum Output<'a> {
    Best(&'a mut BestMatch),
    Map(&'a mut [f32]),
}

struct Scores {
    values: Vec<f32>,
    width: usize,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
}
impl Scores {
    fn center(&self, i: usize) -> Point {
        (
            (self.x0 + i % self.width + self.tw / 2) as i32,
            (self.y0 + i / self.width + self.th / 2) as i32,
        )
    }
}

pub struct Templates {
    images: HashMap<String, Frame>,
    half_ui: bool,
    matcher: OpenCv,
}
impl Templates {
    pub fn load_backend(root: &Path) -> Result<Self> {
        Ok(Self {
            images: HashMap::new(),
            half_ui: false,
            matcher: OpenCv::load(&root.join("runtime"))?,
        })
    }
    pub fn decode_image(&self, path: &Path) -> Result<Frame> {
        let data = std::fs::read(path)?;
        anyhow::ensure!(data.len() <= i32::MAX as usize, "image file too large");
        let (mut w, mut h) = (0, 0);
        let rc = unsafe {
            (self.matcher.decode)(data.as_ptr(), data.len(), &mut w, &mut h, null_mut(), 0)
        };
        anyhow::ensure!(
            rc == 0 && w > 0 && h > 0 && w <= 16384 && h <= 16384,
            "unsupported image"
        );
        let mut bgr = vec![0; w as usize * h as usize * 3];
        let rc = unsafe {
            (self.matcher.decode)(
                data.as_ptr(),
                data.len(),
                &mut w,
                &mut h,
                bgr.as_mut_ptr(),
                bgr.len(),
            )
        };
        anyhow::ensure!(rc == 0, "image decode failed");
        Ok(Frame {
            width: w as u32,
            height: h as u32,
            bgr,
        })
    }
    pub fn draw_grid(&self, f: &mut Frame) -> Result<()> {
        let rc =
            unsafe { (self.matcher.grid)(f.bgr.as_mut_ptr(), f.width as i32, f.height as i32) };
        anyhow::ensure!(rc == 0, "draw grid failed");
        Ok(())
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let runtime = dir
            .parent()
            .context("ไม่พบ runtime ของโปรเจกต์")?
            .join("runtime");
        let matcher = OpenCv::load(&runtime)?;
        let mut images = HashMap::new();
        fn walk(base: &Path, dir: &Path, images: &mut HashMap<String, Frame>) -> Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    walk(base, &path, images)?;
                } else if path
                    .extension()
                    .and_then(|v| v.to_str())
                    .map(|v| v.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
                {
                    let key = path
                        .strip_prefix(base)?
                        .with_extension("")
                        .to_string_lossy()
                        .replace('\\', "/");
                    images.insert(key, read_png(&path)?);
                }
            }
            Ok(())
        }
        walk(dir, dir, &mut images)?;
        Ok(Self { images, matcher, half_ui: false })
    }
    // Half-size UI text loses fine strokes. Match the corresponding
    // reconstructed template without lowering the free-counter threshold.
    pub fn half_ui(&self) -> bool {
        self.half_ui
    }

    pub fn prepare_half_ui(&mut self) {
        if self.half_ui {
            return;
        }
        self.half_ui = true;
        // Prefer native 960x540 references for small labels and quantity checks.
        let overrides: Vec<_> = self.images.keys()
            .filter(|key| key.starts_with("half/"))
            .cloned()
            .collect();
        for name in [
            "daily/sweet_zero", "daily/sweet_one", "daily/sweet_two", "daily/sweet_three",
            "daily/level_title", "launch/disconnect_message",
            "battle/lives_label", "battle/score_label", "battle/time",
            "battle/life_0", "battle/life_1", "battle/life_2", "battle/life_3",
            "battle/result_confirm", "battle/time_zero",
            "exchange/title",
            "exchange/icon", "exchange/mark", "exchange/check", "exchange/exit",
            "supply/hp_tab", "supply/mp_tab", "supply/key_start", "supply/key",
            "gold/inside_exit", "supply/mp",
        ] {
            if let Some(mut t) = self.images.remove(name) {
                let (w, h) = (t.width as i32, t.height as i32);
                if w >= 2 && h >= 2 {
                    let rows = h / 2;
                    let half = self.resize(&t.bgr, w, h, 3, w / 2, rows, true);
                    t.bgr = self.resize(&half, w / 2, rows, 3, w, h, false);
                    // The cooldown overlay covers the upper edge of the MP icon.
                    if name == "supply/mp" && h > 10 {
                        t = crop(&t, (8, h, 0, w));
                    }
                }
                self.images.insert(name.to_owned(), t);
            }
        }
        for key in overrides {
            if let Some(image) = self.images.remove(&key) {
                self.images.insert(key["half/".len()..].to_owned(), image);
            }
        }
    }
    pub fn get(&self, name: &str) -> Option<&Frame> {
        self.images.get(name)
    }
    pub fn names(&self, prefix: &str) -> Vec<&str> {
        let mut n: Vec<_> = self
            .images
            .keys()
            .filter(|n| n.starts_with(prefix))
            .map(String::as_str)
            .collect();
        n.sort();
        n
    }
    pub fn best(&self, f: &Frame, p: &Frame, r: Region, gray: bool) -> Option<(f32, Point)> {
        self.matcher.best(f, p, r, gray)
    }
    pub fn hits(&self, f: &Frame, p: &Frame, r: Region, th: f32) -> Vec<(f32, Point)> {
        self.hits_with_mode(f, p, r, th, false)
    }
    pub fn hits_with_mode(
        &self,
        f: &Frame,
        p: &Frame,
        r: Region,
        th: f32,
        gray: bool,
    ) -> Vec<(f32, Point)> {
        let Some(m) = self.matcher.map(f, p, r, gray) else {
            return vec![];
        };
        let mut hits: Vec<_> = m
            .values
            .iter()
            .enumerate()
            .filter(|(_, s)| **s >= th)
            .map(|(i, s)| (*s, m.center(i)))
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        hits
    }
    pub fn top(&self, f: &Frame, name: &str, r: Region, th: f32) -> Option<Point> {
        let p = self.get(name)?;
        let (x, y) = self.find(f, name, r, th, false)?;
        Some((x - p.width as i32 / 2, y - p.height as i32 / 2))
    }
    pub fn hsv(&self, f: &Frame) -> Vec<u8> {
        self.convert_frame(f, true)
    }
    pub fn gray(&self, f: &Frame) -> Vec<u8> {
        self.convert_frame(f, false)
    }
    fn convert_frame(&self, f: &Frame, hsv: bool) -> Vec<u8> {
        let mut out = vec![0; (f.width * f.height) as usize * if hsv { 3 } else { 1 }];
        let rc = unsafe {
            (self.matcher.convert)(
                f.bgr.as_ptr(),
                f.width as i32,
                f.height as i32,
                hsv as i32,
                out.as_mut_ptr(),
            )
        };
        assert_eq!(rc, 0);
        out
    }
    pub fn resize(
        &self,
        data: &[u8],
        w: i32,
        h: i32,
        ch: i32,
        ow: i32,
        oh: i32,
        area: bool,
    ) -> Vec<u8> {
        assert!(w > 0 && h > 0 && ow > 0 && oh > 0 && data.len() == (w * h * ch) as usize);
        let mut out = vec![0; (ow * oh * ch) as usize];
        let rc = unsafe {
            (self.matcher.resize)(
                data.as_ptr(),
                w,
                h,
                ch,
                out.as_mut_ptr(),
                ow,
                oh,
                area as i32,
            )
        };
        assert_eq!(rc, 0);
        out
    }
    pub fn blobs(&self, mask: &[u8], w: i32, h: i32, kernel: i32, components: bool) -> Vec<Blob> {
        if w <= 0 || h <= 0 || mask.len() != (w * h) as usize {
            return vec![];
        }
        let mut out = vec![Blob::default(); 1024];
        loop {
            let n = unsafe {
                (self.matcher.blobs)(
                    mask.as_ptr(),
                    w,
                    h,
                    kernel,
                    components as i32,
                    out.as_mut_ptr(),
                    out.len() as i32,
                )
            };
            if n < 0 {
                return vec![];
            }
            if n as usize <= out.len() {
                out.truncate(n as usize);
                return out;
            }
            out.resize(n as usize, Blob::default());
        }
    }
    pub fn backend_info(&self) -> &str {
        &self.matcher.info
    }
    pub fn require(&self, names: &[&str]) -> Result<()> {
        for name in names {
            anyhow::ensure!(self.images.contains_key(*name), "missing template {name}");
        }
        Ok(())
    }
    pub fn find(
        &self,
        image: &Frame,
        name: &str,
        region: Region,
        threshold: f32,
        gray: bool,
    ) -> Option<Point> {
        let template = self.images.get(name)?;
        let (score, point) = self.matcher.best(image, template, region, gray)?;
        (score >= threshold).then_some(point)
    }
    pub fn score(&self, image: &Frame, name: &str, region: Region) -> Option<f32> {
        let template = self.images.get(name)?;
        self.matcher
            .best(image, template, region, false)
            .map(|(score, _)| score)
    }
    pub fn all_best(
        &self,
        image: &Frame,
        name: &str,
        region: Region,
        threshold: f32,
        dedup: i32,
    ) -> Vec<Point> {
        let Some(template) = self.images.get(name) else {
            return vec![];
        };
        let Some(scores) = self.matcher.map(image, template, region, false) else {
            return vec![];
        };
        let mut candidates: Vec<_> = scores
            .values
            .iter()
            .enumerate()
            .filter(|(_, v)| **v >= threshold)
            .collect();
        candidates.sort_by(|a, b| b.1.total_cmp(a.1));
        let mut points: Vec<Point> = Vec::new();
        for (i, _) in candidates {
            let (x, y) = scores.center(i);
            if points
                .iter()
                .all(|&(px, py)| (x - px).abs() > dedup || (y - py).abs() > dedup)
            {
                points.push((x, y));
            }
        }
        points.sort_by_key(|p| p.1);
        points
    }
    pub fn contains(&self, image: &Frame, name: &str, region: Region, threshold: f32) -> bool {
        self.find(image, name, region, threshold, false).is_some()
    }
    pub fn all(&self, image: &Frame, name: &str, region: Region, threshold: f32) -> Vec<Point> {
        let Some(template) = self.images.get(name) else {
            return vec![];
        };
        let Some(scores) = self.matcher.map(image, template, region, false) else {
            return vec![];
        };
        let mut points: Vec<Point> = Vec::new();
        for (i, &value) in scores.values.iter().enumerate() {
            if value >= threshold {
                let (x, y) = scores.center(i);
                if points
                    .iter()
                    .all(|&(px, py)| (x - px).abs() > 50 || (y - py).abs() > 50)
                {
                    points.push((x, y));
                }
            }
        }
        points
    }
}

pub fn read_png(path: &Path) -> Result<Frame> {
    let mut decoder = png::Decoder::new(
        std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?,
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer)?;
    let mut bgr = Vec::with_capacity(info.width as usize * info.height as usize * 3);
    let data = &buffer[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgb => {
            for p in data.chunks_exact(3) {
                bgr.extend_from_slice(&[p[2], p[1], p[0]])
            }
        }
        png::ColorType::Rgba => {
            for p in data.chunks_exact(4) {
                bgr.extend_from_slice(&[p[2], p[1], p[0]])
            }
        }
        png::ColorType::Grayscale => {
            for &v in data {
                bgr.extend_from_slice(&[v, v, v])
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for p in data.chunks_exact(2) {
                bgr.extend_from_slice(&[p[0], p[0], p[0]])
            }
        }
        _ => anyhow::bail!("unsupported PNG"),
    }
    Ok(Frame {
        width: info.width,
        height: info.height,
        bgr,
    })
}
pub fn pixels(image: &Frame, region: Region) -> impl Iterator<Item = &[u8]> {
    let (y1, y2, x1, x2) = bounds(image, region);
    let width = image.width as usize;
    (y1..y2)
        .flat_map(move |y| image.bgr[(y * width + x1) * 3..(y * width + x2) * 3].chunks_exact(3))
}
fn bounds(frame: &Frame, (y1, y2, x1, x2): Region) -> (usize, usize, usize, usize) {
    (
        y1.clamp(0, frame.height as i32) as usize,
        y2.clamp(0, frame.height as i32) as usize,
        x1.clamp(0, frame.width as i32) as usize,
        x2.clamp(0, frame.width as i32) as usize,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locate_shifted_template() {
        let matcher = OpenCv::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime")).unwrap();
        assert!(matcher.info.contains("Intel IPP ON"));
        let mut state = 0x1a2b3c4du32;
        let image = Frame {
            width: 128,
            height: 128,
            bgr: (0..128 * 128 * 3)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    (state >> 24) as u8
                })
                .collect(),
        };
        let mut bgr = Vec::new();
        for y in 40..57 {
            bgr.extend_from_slice(&image.bgr[(y * 128 + 71) * 3..(y * 128 + 89) * 3]);
        }
        let template = Frame {
            width: 18,
            height: 17,
            bgr,
        };
        // Non-contiguous ROI checks that the bridge uses the original frame stride.
        let region = (20, 100, 20, 110);
        let scores = matcher.map(&image, &template, region, false).unwrap();
        let i = (40 - 20) * scores.width + (71 - 20);
        assert!(scores.values[i] > 0.999);
        assert_eq!(scores.center(i), (80, 48));
        for gray in [true, false] {
            let (score, point) = matcher.best(&image, &template, region, gray).unwrap();
            assert!(score > 0.999);
            assert_eq!(point, (80, 48));
        }
    }
}

pub const WHOLE: Region = (0, i32::MAX, 0, i32::MAX);
pub fn crop(f: &Frame, r: Region) -> Frame {
    let (y0, y1, x0, x1) = bounds(f, r);
    let mut bgr = vec![];
    if y0 < y1 && x0 < x1 {
        for y in y0..y1 {
            let a = (y * f.width as usize + x0) * 3;
            bgr.extend_from_slice(&f.bgr[a..a + (x1 - x0) * 3]);
        }
    }
    Frame {
        width: x1.saturating_sub(x0) as u32,
        height: y1.saturating_sub(y0) as u32,
        bgr,
    }
}
pub fn mask(hsv: &[u8], pred: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    hsv.chunks_exact(3)
        .map(|p| if pred(p) { 255 } else { 0 })
        .collect()
}
pub fn in_range(p: &[u8], lo: [u8; 3], hi: [u8; 3]) -> bool {
    (0..3).all(|i| p[i] >= lo[i] && p[i] <= hi[i])
}
pub fn ratio(hsv: &[u8], pred: impl Fn(&[u8]) -> bool) -> f64 {
    if hsv.is_empty() {
        return 0.0;
    }
    hsv.chunks_exact(3).filter(|p| pred(p)).count() as f64 / (hsv.len() / 3) as f64
}
pub fn gray_frame(data: Vec<u8>, w: i32, h: i32) -> Frame {
    Frame {
        width: w as u32,
        height: h as u32,
        bgr: data.into_iter().flat_map(|p| [p, p, p]).collect(),
    }
}
pub fn gray_crop(data: &[u8], w: i32, b: Blob) -> Vec<u8> {
    (b.y..b.y + b.h)
        .flat_map(|y| {
            data[(y * w + b.x) as usize..(y * w + b.x + b.w) as usize]
                .iter()
                .copied()
        })
        .collect()
}

// Compare small translucent HUD glyphs after subtracting the local background.
pub(crate) fn hud_similarity(samples: &[(f32, f32)]) -> f32 {
    let n = samples.len() as f32;
    if n == 0.0 { return 0.0; }
    let a = samples.iter().map(|p| p.0).sum::<f32>() / n;
    let b = samples.iter().map(|p| p.1).sum::<f32>() / n;
    let mut aa = 0.0;
    let mut bb = 0.0;
    let mut ab = 0.0;
    for &(pixel, glyph) in samples {
        let x = pixel - a;
        let y = glyph - b;
        aa += x*x;
        bb += y*y;
        ab += x*y;
    }
    if aa < n * 12.0 * 12.0 || bb == 0.0 { return 0.0; }
    ab / (aa * bb).sqrt()
}
