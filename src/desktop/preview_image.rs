//! Image decoding and typesetting run off the UI thread, separately from Markdown parsing.
use cpui::Bitmap;
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::LoopCount,
};
use joytext::markdown::{MAX_DIAGRAM_BYTES, MAX_DIAGRAM_LINES};
use ratex_types::{color::Color, math_style::MathStyle};
use resvg::{tiny_skia, usvg};
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

mod cache;
mod remote;
#[cfg(windows)]
mod wic;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_MATH_BYTES: usize = 4096;
pub(super) const MATH_EM: f32 = 40.0;
pub(super) const DIAGRAM_SCALE: f32 = 2.0;

fn read_bounded(reader: impl Read) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewImage {
    Local(PathBuf),
    Remote(String),
    Math {
        tex: String,
        display: bool,
        dark: bool,
    },
    Diagram {
        code: String,
        dark: bool,
    },
}

impl PreviewImage {
    pub(super) fn remote(src: &str) -> Option<Self> {
        remote::url(src).map(|url| Self::Remote(url.to_owned()))
    }

    pub fn render(&self, width: u32) -> Option<RenderedImage> {
        // Invalid/incomplete input must not take down the shared preview worker.
        std::panic::catch_unwind(|| match self {
            Self::Local(path) => read_local(path, width),
            Self::Remote(url) => remote::load(url, width),
            Self::Math { tex, display, dark } => {
                formula(tex, *display, *dark).map(RenderedImage::Still)
            }
            Self::Diagram { code, dark } => diagram(code, *dark).map(RenderedImage::Still),
        })
        .ok()
        .flatten()
    }
}

pub enum RenderedImage {
    Still(Bitmap),
    Fitted {
        bitmap: Bitmap,
        natural: (u32, u32),
        requested: u32,
    },
    Animated {
        // Exclusive frame end times, in milliseconds from the start of a cycle.
        frames: Vec<(u64, Bitmap)>,
        loops: LoopCount,
        start: Instant,
    },
}

impl RenderedImage {
    pub(super) fn pixels(&self) -> u64 {
        let pixels = |bmp: &Bitmap| u64::from(bmp.size().0) * u64::from(bmp.size().1);
        match self {
            Self::Still(bmp) | Self::Fitted { bitmap: bmp, .. } => pixels(bmp),
            Self::Animated { frames, .. } => frames.iter().map(|(_, bmp)| pixels(bmp)).sum(),
        }
    }

    pub(super) fn frame(&self, now: Instant) -> (&Bitmap, Option<Duration>) {
        match self {
            Self::Still(bmp) | Self::Fitted { bitmap: bmp, .. } => (bmp, None),
            Self::Animated {
                frames,
                start,
                loops,
            } => {
                let (period, last) = frames.last().expect("at least two frames");
                let elapsed = now.saturating_duration_since(*start).as_millis() as u64;
                if let LoopCount::Finite(n) = loops
                    && elapsed / period >= u64::from(n.get())
                {
                    return (last, None);
                }
                let offset = elapsed % period;
                let (end, bmp) = &frames[frames.partition_point(|(end, _)| *end <= offset)];
                (bmp, Some(Duration::from_millis(end - offset)))
            }
        }
    }
}

fn read_local(path: &Path, width: u32) -> Option<RenderedImage> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    decode_at_width(&read_bounded(fs::File::open(path).ok()?)?, width)
}

#[cfg(test)]
fn decode(bytes: &[u8]) -> Option<RenderedImage> {
    decode_at_width(bytes, 2048)
}

fn decode_at_width(bytes: &[u8], width: u32) -> Option<RenderedImage> {
    // URLs frequently have no file extension. Trust the bytes, not the suffix.
    #[cfg(windows)]
    if wic::recognizes(bytes) {
        return wic::decode(bytes).map(RenderedImage::Still);
    }
    let Ok(format) = image::guess_format(bytes) else {
        let svg = std::str::from_utf8(bytes).ok()?;
        if !svg
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
            || !svg.contains("<svg")
        {
            return None;
        }
        return rasterize(svg, 1.0).map(RenderedImage::Still);
    };
    let mut limits = image::Limits::default();
    if format == ImageFormat::Jpeg
        && let Some(image) = reduced_jpeg(bytes, width)
    {
        return Some(image);
    }
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    let cursor = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(cursor).ok()?;
            decoder.set_limits(limits).ok()?;
            check_canvas(decoder.dimensions())?;
            animation(decoder)
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(cursor, limits).ok()?;
            if decoder.is_apng().ok()? {
                check_canvas(decoder.dimensions())?;
                animation(decoder.apng().ok()?)
            } else {
                still(decoder, width)
            }
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(cursor).ok()?;
            decoder.set_limits(limits).ok()?;
            if decoder.has_animation() {
                check_canvas(decoder.dimensions())?;
                animation(decoder)
            } else {
                still(decoder, width)
            }
        }
        _ => {
            let mut reader = image::ImageReader::with_format(cursor, format);
            reader.limits(limits);
            still(reader.into_decoder().ok()?, width)
        }
    }
}

fn check_canvas((w, h): (u32, u32)) -> Option<()> {
    ((1..=8192).contains(&w)
        && (1..=8192).contains(&h)
        && u64::from(w) * u64::from(h) * 4 <= MAX_DECODE_BYTES)
        .then_some(())
}

/// Reconstruct only the DCT samples needed at preview resolution. Unusual
/// colour spaces and EXIF rotation go through the regular image decoder.
fn reduced_jpeg(bytes: &[u8], width: u32) -> Option<RenderedImage> {
    use zune_jpeg::{
        JpegDecoder, JpegScale,
        zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
    };
    let options = DecoderOptions::default()
        .set_max_width(8192)
        .set_max_height(8192)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let (w, h) = decoder.dimensions()?;
    let natural = (w as u32, h as u32);
    check_canvas(natural)?;
    if decoder
        .exif()
        .and_then(|data| image::metadata::Orientation::from_exif_chunk(data))
        .is_some_and(|orientation| orientation != image::metadata::Orientation::NoTransforms)
    {
        return None;
    }
    let width = width.clamp(1, 2048);
    let scale = [JpegScale::Eighth, JpegScale::Quarter, JpegScale::Half]
        .into_iter()
        .find(|s| w >= width as usize * s.denominator())?;
    let (sw, sh) = decoder.scaled_dimensions(scale)?;
    let len = decoder.scaled_output_buffer_size(scale)?;
    if len != sw * sh * 4 {
        return None;
    }
    let mut rgba = vec![0; len];
    decoder.decode_scaled_into(scale, &mut rgba).ok()?;
    fit_bitmap(natural, (sw as u32, sh as u32), width, rgba)
}

fn fit_bitmap(
    natural: (u32, u32),
    (w, h): (u32, u32),
    width: u32,
    rgba: Vec<u8>,
) -> Option<RenderedImage> {
    let ratio = (width as f64 / natural.0 as f64).min(2048.0 / natural.1 as f64);
    let size = (
        (natural.0 as f64 * ratio).round().max(1.0) as u32,
        (natural.1 as f64 * ratio).round().max(1.0) as u32,
    );
    let pixels = if size == (w, h) {
        rgba
    } else {
        cpui_render::scale_rgba(&rgba, w, (0, 0, w, h), size)
    };
    Some(RenderedImage::Fitted {
        bitmap: Bitmap::from_rgba(size.0, size.1, pixels)?,
        natural,
        requested: width,
    })
}

fn still(mut decoder: impl ImageDecoder, width: u32) -> Option<RenderedImage> {
    check_canvas(decoder.dimensions())?;
    if decoder.total_bytes() > MAX_DECODE_BYTES {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let natural = (image.width(), image.height());
    let width = width.clamp(1, 2048);
    // Keep the resampling off the presentation thread and the LRU proportional
    // to the displayed pixels. Layout still uses the original dimensions.
    if natural.0 > width {
        return fit_bitmap(natural, natural, width, image.into_rgba8().into_raw());
    }
    bitmap(image).map(RenderedImage::Still)
}

fn bitmap(image: DynamicImage) -> Option<Bitmap> {
    let image = if image.width().max(image.height()) > 2048 {
        image.thumbnail(2048, 2048)
    } else {
        image
    }
    .into_rgba8();
    Bitmap::from_rgba(image.width(), image.height(), image.into_raw())
}

fn animation<'a>(decoder: impl AnimationDecoder<'a>) -> Option<RenderedImage> {
    const MAX_FRAMES: usize = 180;
    const MAX_PIXELS: u64 = 6 * 1024 * 1024;
    let loops = decoder.loop_count();
    let mut frames = Vec::new();
    let mut pixels = 0;
    let mut end = 0;
    for frame in decoder.into_frames() {
        let Ok(frame) = frame else { break };
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let rgba = frame.into_buffer();
        pixels += u64::from(rgba.width()) * u64::from(rgba.height());
        if !frames.is_empty() && (frames.len() == MAX_FRAMES || pixels > MAX_PIXELS) {
            // A long/high-resolution animation remains useful as a still.
            frames.truncate(1);
            break;
        }
        end += u64::from((numerator / denominator).max(20));
        frames.push((end, bitmap(DynamicImage::ImageRgba8(rgba))?));
    }
    if frames.len() < 2 {
        return Some(RenderedImage::Still(frames.pop()?.1));
    }
    Some(RenderedImage::Animated {
        frames,
        loops,
        start: Instant::now(),
    })
}

fn formula(tex: &str, display: bool, dark: bool) -> Option<Bitmap> {
    if tex.trim().is_empty() || tex.len() > MAX_MATH_BYTES {
        return None;
    }
    let ast = ratex_parser::parser::parse(tex).ok()?;
    let layout = ratex_layout::LayoutOptions::default()
        .with_style(if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        })
        .with_color(if dark { Color::WHITE } else { Color::BLACK });
    let list = ratex_layout::to_display_list(&ratex_layout::layout(&ast, &layout));
    let options = ratex_svg::SvgOptions {
        font_size: MATH_EM.into(),
        padding: 4.0,
        embed_glyphs: true,
        ..Default::default()
    };
    let svg =
        ratex_svg::render_to_svg_with_color_syntax(&list, &options, ratex_svg::SvgColorSyntax::Rgb);
    rasterize(&svg, 1.0)
}

fn diagram(code: &str, dark: bool) -> Option<Bitmap> {
    if code.len() > MAX_DIAGRAM_BYTES || code.lines().count() > MAX_DIAGRAM_LINES {
        return None;
    }
    let mut options = mermaid_rs_renderer::RenderOptions::default();
    if dark {
        options.theme = mermaid_rs_renderer::Theme::dark();
    }
    let svg = mermaid_rs_renderer::render_with_options(code, options).ok()?;
    rasterize(&svg, DIAGRAM_SCALE)
}

fn rasterize(svg: &str, scale: f32) -> Option<Bitmap> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        #[cfg(windows)]
        db.set_sans_serif_family("Microsoft YaHei");
        Arc::new(db)
    });
    let mut options = usvg::Options::default();
    // Previewing a document must never follow SVG image references.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    if svg.contains("<text") {
        options.fontdb = Arc::clone(&FONTS);
    }
    let tree = usvg::Tree::from_str(svg, &options).ok()?;
    let (w, h) = (tree.size().width() * scale, tree.size().height() * scale);
    if !(1.0..=8192.0).contains(&w) || !(1.0..=8192.0).contains(&h) || w * h > 4_194_304.0 {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(w.ceil() as u32, h.ceil() as u32)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    if !pixmap.pixels().iter().any(|p| p.alpha() > 0) {
        return None;
    }
    let (width, height) = (pixmap.width(), pixmap.height());
    // tiny-skia stores premultiplied components, CPUI takes straight RGBA.
    let mut rgba = pixmap.take();
    for p in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(p[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut p[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha) as u8;
            }
        }
    }
    Bitmap::from_rgba(width, height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_jpeg_keeps_intrinsic_size_and_fits_the_pane() {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::RgbImage::from_pixel(
                800,
                450,
                image::Rgb([42, 0, 255]),
            ))
            .unwrap();
        let RenderedImage::Fitted {
            bitmap,
            natural,
            requested,
        } = reduced_jpeg(&bytes, 195).unwrap()
        else {
            panic!("expected a scaled JPEG")
        };
        assert_eq!(natural, (800, 450));
        assert_eq!(requested, 195);
        assert_eq!(bitmap.size(), (195, 110));
        assert!(reduced_jpeg(&bytes, 401).is_none());
        assert!(reduced_jpeg(&bytes[..12], 195).is_none());
    }

    #[test]
    fn animated_gif_respects_frame_timing_cache_size_and_loop_count() {
        use image::{
            Delay, Frame, Rgba, RgbaImage,
            codecs::gif::{GifEncoder, Repeat},
        };
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(Repeat::Finite(2)).unwrap();
            for (color, delay) in [([255, 0, 0, 255], 50), ([0, 0, 255, 255], 100)] {
                let rgba = RgbaImage::from_pixel(2, 3, Rgba(color));
                encoder
                    .encode_frame(Frame::from_parts(
                        rgba,
                        0,
                        0,
                        Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        let image = decode(&bytes).unwrap();
        let RenderedImage::Animated { start, .. } = &image else {
            panic!("GIF was flattened")
        };
        let at = |ms| image.frame(*start + Duration::from_millis(ms));
        assert_eq!(image.pixels(), 12);
        assert_eq!(at(0).1, Some(Duration::from_millis(50)));
        assert!(at(0).0 != at(50).0);
        assert_eq!(at(50).1, Some(Duration::from_millis(100)));
        assert!(at(150).0 == at(0).0);
        assert!(at(300).0 == at(50).0);
        assert_eq!(at(300).1, None);
    }

    #[test]
    fn invalid_and_oversized_images_are_rejected_before_display() {
        assert!(decode(b"404 not found").is_none());
        assert!(decode(b"GIF89a\xff\xff\xff\xff").is_none());
        assert!(check_canvas((8192, 8192)).is_none());
        assert!(read_bounded(std::io::repeat(0)).is_none());
        assert!(read_bounded(Cursor::new(b"short")).is_some());
    }

    #[test]
    fn renders_math_and_falls_back_for_incomplete_or_oversized_input() {
        let inline = formula("E=mc^2", false, false).unwrap();
        let matrix = formula(r"\begin{pmatrix}a&b\\c&d\end{pmatrix}", true, true).unwrap();
        assert!(inline.size().0 > inline.size().1);
        assert!(matrix.size().1 > inline.size().1);
        assert!(formula(r"\frac{a}{", true, false).is_none());
        assert!(formula(&"x".repeat(MAX_MATH_BYTES + 1), false, false).is_none());
        assert!(rasterize(r#"<svg width="8000" height="8000"/>"#, 1.0).is_none());
    }

    #[test]
    fn diagrams_render_without_a_browser() {
        for code in [
            "graph TD\nA[开始] --> B{结束}",
            "sequenceDiagram\nA->>B: Hello",
            "classDiagram\nAnimal <|-- Cat",
            "stateDiagram-v2\n[*] --> Start\nStart --> [*]",
            "gantt\ndateFormat YYYY-MM-DD\nsection Plan\nTest :t1, 2026-12-01, 3d",
            "pie title Test\n\"A\" : 3\n\"B\" : 1",
            "erDiagram\nUSER ||--o{ ORDER : places",
            "mindmap\n  root((Topic))\n    A\n    B",
            "journey\n  title Test\n  section Shop\n    Buy: 5: User",
        ] {
            assert!(diagram(code, false).is_some(), "{code}");
        }
        assert!(diagram("graph LR\nA --> B", true).is_some());
        assert!(diagram("unsupported diagram", false).is_none());
        assert!(diagram(&"graph TD\n".repeat(MAX_DIAGRAM_LINES + 1), false).is_none());
    }

    #[test]
    fn local_image_formats_preserve_small_dimensions_and_ignore_svg_file_references() {
        let dir = tempfile::tempdir().unwrap();
        let image = image::RgbImage::from_pixel(12, 8, image::Rgb([10, 20, 30]));
        for ext in ["png", "jpg", "gif", "bmp", "ico", "webp"] {
            let path = dir.path().join(format!("test.{ext}"));
            if ext == "ico" {
                // ICO embeds a 32-bit PNG, even when all pixels are opaque.
                image::DynamicImage::ImageRgb8(image.clone())
                    .into_rgba8()
                    .save(&path)
                    .unwrap();
            } else {
                image.save(&path).unwrap();
            }
            assert_eq!(
                read_local(&path, 2048)
                    .unwrap_or_else(|| panic!("{ext}"))
                    .frame(Instant::now())
                    .0
                    .size(),
                (12, 8)
            );
        }
        let svg = dir.path().join("test.svg");
        fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8"><rect width="16" height="8"/></svg>"#).unwrap();
        assert_eq!(
            read_local(&svg, 2048)
                .unwrap()
                .frame(Instant::now())
                .0
                .size(),
            (16, 8)
        );
        let reference = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="8"><image xlink:href="{}" width="16" height="8"/></svg>"#,
            svg.display()
        );
        assert!(rasterize(&reference, 1.0).is_none());
    }
}
