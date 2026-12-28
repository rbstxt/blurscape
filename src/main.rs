//! Inkscape effect: reads an SVG, replaces the selection with a blurred
//! raster, writes the new SVG to stdout. Anything on stderr is shown to the
//! user by Inkscape.

mod gpu;
mod inkscape;
mod svg;

use gpu::{Blur, Error, Gpu, Image, Pattern};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::time::Instant;

struct Options {
    values: HashMap<String, String>,
    ids: HashSet<String>,
    file: Option<String>,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Self {
        let mut o = Options { values: HashMap::new(), ids: HashSet::new(), file: None };
        for arg in args {
            match arg.strip_prefix("--") {
                Some(opt) => {
                    let (k, v) = opt.split_once('=').unwrap_or((opt, ""));
                    if k == "id" {
                        o.ids.insert(v.to_string());
                    } else {
                        o.values.insert(k.to_string(), v.to_string());
                    }
                }
                None => o.file = Some(arg),
            }
        }
        o
    }

    fn text(&self, key: &str) -> &str {
        self.values.get(key).map_or("", |s| s)
    }

    fn num(&self, key: &str, default: f64, min: f64, max: f64) -> f64 {
        let v = self.text(key).replace(',', ".").parse().unwrap_or(default);
        if v.is_nan() { default } else { v.clamp(min, max) }
    }

    /// `scale` is raster pixels per document unit.
    fn blur(&self, scale: f64) -> Blur {
        let length = self.num("length", 20.0, 0.0, 1e5) * scale;
        let angle = self.num("angle", 0.0, -360.0, 360.0);
        let samples = self.num("samples", 50.0, 2.0, 500.0) as u32;
        let center = [
            self.num("centerx", 50.0, 0.0, 100.0) / 100.0,
            self.num("centery", 50.0, 0.0, 100.0) / 100.0,
        ];
        let smooth = self.text("profile") != "linear";
        let diameter = self.num("diameter", 30.0, 0.0, 1e5) * scale;
        let field = |pattern| Blur::Field { pattern, length, angle, samples, center, smooth };
        match self.text("mode") {
            "motion" => Blur::Streak { length, angle, arms: 1, smooth },
            "cross" => {
                Blur::Streak { length, angle, arms: self.num("arms", 2.0, 1.0, 6.0) as u32, smooth }
            }
            "zoom" => Blur::Zoom {
                strength: self.num("zoom", 25.0, 0.0, 1000.0) / 100.0,
                samples,
                center,
                smooth,
            },
            "spin" => {
                Blur::Spin { angle: self.num("spin", 30.0, -360.0, 360.0), samples, center, smooth }
            }
            "vector" => match self.text("pattern") {
                "radial" => field(Pattern::Radial),
                "tangential" => field(Pattern::Tangential),
                "swirl" => field(Pattern::Swirl),
                "wave" => field(Pattern::Wave),
                _ => Blur::Streak { length, angle, arms: 1, smooth },
            },
            "lens" => {
                Blur::Lens { diameter, softness: self.num("softness", 50.0, 0.0, 100.0) / 100.0 }
            }
            "bokeh" => Blur::Bokeh {
                diameter,
                blades: self.num("blades", 0.0, 0.0, 9.0) as u32,
                highlights: self.num("highlights", 80.0, 0.0, 200.0) / 50.0,
            },
            _ => Blur::Gaussian { sigma: self.num("radius", 5.0, 0.0, 1e5) * scale },
        }
    }

    fn japanese(&self) -> bool {
        match self.text("lang") {
            "ja" => true,
            "en" => false,
            _ => ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .filter_map(|k| std::env::var(k).ok())
                .find(|v| !v.is_empty())
                .is_some_and(|v| v.starts_with("ja")),
        }
    }
}

pub enum Failure {
    NoSelection,
    Empty,
    TooLarge(u64, u64),
    Render(String),
    Gpu(String),
    Document(String),
}

impl Failure {
    fn message(&self, ja: bool) -> String {
        match (self, ja) {
            (Failure::NoSelection, false) => "Select at least one object to blur.".into(),
            (Failure::NoSelection, true) => {
                "ぼかすオブジェクトを1つ以上選択してください。".into()
            }
            (Failure::Empty, false) => "The selection has zero size.".into(),
            (Failure::Empty, true) => "選択範囲のサイズがゼロです。".into(),
            (Failure::TooLarge(w, h), false) => {
                format!("The result would be too large ({w}x{h}). Lower the DPI.")
            }
            (Failure::TooLarge(w, h), true) => {
                format!("結果の画像が大きすぎます ({w}x{h})。DPI を下げてください。")
            }
            (Failure::Render(e), false) => format!("Rendering the selection failed: {e}"),
            (Failure::Render(e), true) => format!("選択範囲のレンダーに失敗しました: {e}"),
            (Failure::Gpu(e), false) => format!("GPU error: {e}"),
            (Failure::Gpu(e), true) => format!("GPU エラー: {e}"),
            (Failure::Document(e), false) => format!("Could not read the document: {e}"),
            (Failure::Document(e), true) => format!("ドキュメントを読み込めません: {e}"),
        }
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::TooLarge(w, h) => Failure::TooLarge(w, h),
            Error::Gpu(e) => Failure::Gpu(e),
        }
    }
}

/// Stage timings on stderr when BLURSCAPE_TIMING is set.
struct Timer(Option<Instant>);

impl Timer {
    fn lap(&mut self, name: &str) {
        if let Some(t) = &mut self.0 {
            eprintln!("{name:>8}: {:6.1} ms", t.elapsed().as_secs_f64() * 1e3);
            *t = Instant::now();
        }
    }
}

fn decode_png(data: &[u8]) -> Result<Image, png::DecodingError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or(png::DecodingError::LimitsExceeded)?];
    let info = reader.next_frame(&mut buf)?;
    if info.color_type == png::ColorType::GrayscaleAlpha {
        buf = buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
    }
    Ok(Image { w: info.width, h: info.height, x: 0, y: 0, data: buf })
}

fn encode_png(img: &Image) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.w, img.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&img.data)?;
    writer.finish()?;
    Ok(out)
}

fn effect(opts: &Options, text: &str, timer: &mut Timer) -> Result<String, Failure> {
    let doc = svg::parse(text).map_err(|e| Failure::Document(e.to_string()))?;
    let groups = svg::groups(&doc, &opts.ids);
    if groups.is_empty() {
        return Err(Failure::NoSelection);
    }
    let dpi = opts.num("dpi", 192.0, 10.0, 1200.0);
    let page = svg::PageMap::new(doc.root_element());
    let work = svg::render_document(text, &doc, &groups);
    let wrappers: Vec<&str> = groups.iter().map(|g| g.wrapper.as_str()).collect();
    let cacheable = !svg::uses_linked_files(&doc);
    timer.lap("parse");

    // The GPU spins up while Inkscape renders.
    let (gpu, renders) = std::thread::scope(|s| {
        let gpu = s.spawn(Gpu::new);
        let renders = inkscape::render(&work, &wrappers, dpi, cacheable);
        (gpu.join().unwrap(), renders)
    });
    let (gpu, renders) = (gpu?, renders?);
    timer.lap("render");

    let dither = opts.num("dither", 0.5, 0.0, 3.0);
    let mut placed = Vec::new();
    for r in renders {
        let [x, y, w, h] = page.rect(r.rect);
        if !(w > 0.0 && h > 0.0) {
            return Err(Failure::Empty);
        }
        let img = decode_png(&r.png).map_err(|e| Failure::Render(e.to_string()))?;
        // Measured from the actual raster, so rounding cannot shift the result.
        let (sx, sy) = (img.w as f64 / w, img.h as f64 / h);
        timer.lap("decode");
        let out = gpu.blur(&img, &opts.blur(page.scale() * dpi / 96.0), dither)?;
        timer.lap("blur");
        let out = gpu::trim(out);
        let png = encode_png(&out).map_err(|e| Failure::Render(e.to_string()))?;
        timer.lap("encode");
        placed.push(svg::Placed {
            rect: [
                x + out.x as f64 / sx,
                y + out.y as f64 / sy,
                out.w as f64 / sx,
                out.h as f64 / sy,
            ],
            png,
        });
    }
    Ok(svg::result_document(text, &groups, &placed))
}

/// `blurscape --png=in.png --out=out.png --mode=...`: blur a file directly,
/// lengths in pixels.
fn blur_file(opts: &Options, timer: &mut Timer) -> Result<(), Failure> {
    let io = |e: std::io::Error| Failure::Render(e.to_string());
    let data = std::fs::read(opts.text("png")).map_err(io)?;
    let img = decode_png(&data).map_err(|e| Failure::Render(e.to_string()))?;
    let gpu = Gpu::new()?;
    timer.lap("setup");
    let out = gpu.blur(&img, &opts.blur(1.0), opts.num("dither", 0.5, 0.0, 3.0))?;
    timer.lap("blur");
    println!("{} {} {} {}", out.x, out.y, out.w, out.h);
    let png = encode_png(&out).map_err(|e| Failure::Render(e.to_string()))?;
    std::fs::write(opts.text("out"), png).map_err(io)
}

fn main() {
    let opts = Options::parse(std::env::args().skip(1));
    let mut timer = Timer(std::env::var_os("BLURSCAPE_TIMING").map(|_| Instant::now()));
    let result = if opts.values.contains_key("png") {
        blur_file(&opts, &mut timer)
    } else {
        opts.file
            .as_ref()
            .ok_or_else(|| Failure::Document("no input file".into()))
            .and_then(|f| std::fs::read_to_string(f).map_err(|e| Failure::Document(e.to_string())))
            .and_then(|text| effect(&opts, &text, &mut timer))
            .and_then(|svg| {
                std::io::stdout()
                    .write_all(svg.as_bytes())
                    .map_err(|e| Failure::Document(e.to_string()))
            })
    };
    timer.lap("write");
    if let Err(e) = result {
        eprintln!("{}", e.message(opts.japanese()));
        std::process::exit(1);
    }
}
