use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageReader, Rgb, RgbImage};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_IMAGE_DIMENSION: u32 = 2000;
pub const DEFAULT_JPEG_QUALITY: u8 = 85;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualBundleItem {
    pub abs_path: PathBuf,
    pub rel_path: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct VisualBundleOptions {
    pub max_dimension: u32,
    pub jpeg_quality: u8,
}

impl Default for VisualBundleOptions {
    fn default() -> Self {
        Self {
            max_dimension: DEFAULT_MAX_IMAGE_DIMENSION,
            jpeg_quality: DEFAULT_JPEG_QUALITY,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualBundleResult {
    pub pdf_path: PathBuf,
    pub image_count: usize,
    pub pdf_bytes: u64,
    pub included_rel_paths: Vec<String>,
}

struct PreparedImage {
    filename: String,
    rel_path: String,
    note: Option<String>,
    encoded_width: u32,
    encoded_height: u32,
    jpeg_bytes: Vec<u8>,
}

fn flatten_to_white_rgb(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as u32;
        let inv = 255 - a;
        let r = ((px[0] as u32 * a + 255 * inv) / 255) as u8;
        let g = ((px[1] as u32 * a + 255 * inv) / 255) as u8;
        let b = ((px[2] as u32 * a + 255 * inv) / 255) as u8;
        rgb.put_pixel(x, y, Rgb([r, g, b]));
    }
    rgb
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn encode_image_preview_data_url(
    abs_path: &Path,
    max_dim: u32,
) -> Result<(String, u64), String> {
    if !abs_path.is_file() {
        return Err(format!("Image file not found: {}", abs_path.display()));
    }
    let file_size = fs::metadata(abs_path).map(|m| m.len()).unwrap_or(0);
    let reader = ImageReader::open(abs_path)
        .map_err(|e| format!("Failed to open image: {}", e))?
        .with_guessed_format()
        .map_err(|e| format!("Failed to detect image format: {}", e))?;
    let decoded = reader
        .decode()
        .map_err(|e| format!("Failed to decode image: {}", e))?;

    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 {
        return Err("Image has zero dimensions.".into());
    }
    let cap = max_dim.max(256);
    let resized = if w > cap || h > cap {
        decoded.resize(cap, cap, FilterType::Triangle)
    } else {
        decoded
    };
    let rgb = flatten_to_white_rgb(&resized);
    let mut jpeg_bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, 84);
    DynamicImage::ImageRgb8(rgb)
        .write_with_encoder(encoder)
        .map_err(|e| format!("Failed encoding preview: {}", e))?;

    let b64 = base64_encode(&jpeg_bytes);
    Ok((format!("data:image/jpeg;base64,{}", b64), file_size))
}

fn sanitize_pdf_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\n' | '\r' | '\t' => out.push(' '),
            ' '..='~' => out.push(ch),
            'đ' => out.push('d'),
            'Đ' => out.push('D'),
            _ => out.push('?'),
        }
    }
    out
}

fn truncate_ascii(input: &str, max_chars: usize) -> String {
    let clean = sanitize_pdf_ascii(input);
    if clean.len() <= max_chars {
        return clean;
    }
    if max_chars <= 3 {
        return clean.chars().take(max_chars).collect();
    }
    let prefix: String = clean.chars().take(max_chars - 3).collect();
    format!("{}...", prefix)
}

fn prepare_image(
    item: &VisualBundleItem,
    options: VisualBundleOptions,
) -> Result<PreparedImage, String> {
    if !item.abs_path.is_file() {
        return Err(format!("Image file not found: {}", item.rel_path));
    }
    let reader = ImageReader::open(&item.abs_path)
        .map_err(|e| format!("Failed to open image {}: {}", item.rel_path, e))?
        .with_guessed_format()
        .map_err(|e| format!("Failed to detect format for {}: {}", item.rel_path, e))?;
    let decoded = reader
        .decode()
        .map_err(|e| format!("Failed to decode image {}: {}", item.rel_path, e))?;

    let (orig_width, orig_height) = decoded.dimensions();
    if orig_width == 0 || orig_height == 0 {
        return Err(format!("Image has zero dimensions: {}", item.rel_path));
    }

    let max_dim = options.max_dimension.max(256);
    let resized = if orig_width > max_dim || orig_height > max_dim {
        decoded.resize(max_dim, max_dim, FilterType::Lanczos3)
    } else {
        decoded
    };
    let (encoded_width, encoded_height) = resized.dimensions();
    let rgb = flatten_to_white_rgb(&resized);

    let mut jpeg_bytes = Vec::new();
    let quality = options.jpeg_quality.clamp(40, 95);
    let encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, quality);
    DynamicImage::ImageRgb8(rgb)
        .write_with_encoder(encoder)
        .map_err(|e| format!("Failed to JPEG-encode {}: {}", item.rel_path, e))?;

    let rel_norm = item.rel_path.replace('\\', "/");
    let filename = Path::new(&rel_norm)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| rel_norm.clone());

    Ok(PreparedImage {
        filename,
        rel_path: rel_norm,
        note: item
            .note
            .as_ref()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        encoded_width,
        encoded_height,
        jpeg_bytes,
    })
}

pub fn format_attached_images_index(image_rel_paths: &[String], pdf_filename: &str) -> String {
    if image_rel_paths.is_empty() {
        return String::new();
    }
    let sep = "=".repeat(80);
    let total = image_rel_paths.len();
    let mut lines = vec![
        String::new(),
        sep.clone(),
        format!("=== ATTACHED IMAGES (VISUAL BUNDLE: {}) ===", pdf_filename),
        "Cross-reference each page in the attached PDF with the project paths below:".to_string(),
        sep,
    ];
    for (idx, rel) in image_rel_paths.iter().enumerate() {
        lines.push(format!(
            "  - [Image {}/{}] Path: {}",
            idx + 1,
            total,
            rel.replace('\\', "/")
        ));
    }
    lines.push(String::new());
    lines.join("\n")
}

pub fn generate_visual_bundle_pdf(
    project_root: &Path,
    items: &[VisualBundleItem],
    output_path: Option<&Path>,
    options: VisualBundleOptions,
) -> Result<VisualBundleResult, String> {
    if items.is_empty() {
        return Err("No images selected for VisualBundle.pdf.".into());
    }

    let mut prepared = Vec::with_capacity(items.len());
    for item in items {
        prepared.push(prepare_image(item, options)?);
    }

    let out_path = match output_path {
        Some(p) if p.is_absolute() => p.to_path_buf(),
        Some(p) => project_root.join(p),
        None => project_root.join("WWtxt").join("VisualBundle.pdf"),
    };
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating PDF output directory: {}", e))?;
        }
    }

    let mut pdf = Pdf::new();
    let mut next_id = 1i32;
    let mut alloc = || {
        let r = Ref::new(next_id);
        next_id += 1;
        r
    };

    let catalog_id = alloc();
    let pages_id = alloc();
    let font_reg_id = alloc();
    let font_bold_id = alloc();
    let font_mono_id = alloc();

    pdf.type1_font(font_reg_id).base_font(Name(b"Helvetica"));
    pdf.type1_font(font_bold_id)
        .base_font(Name(b"Helvetica-Bold"));
    pdf.type1_font(font_mono_id).base_font(Name(b"Courier"));

    let total = prepared.len();
    let mut page_ids = Vec::with_capacity(total);
    let mut included_rel_paths = Vec::with_capacity(total);

    for (idx, img) in prepared.iter().enumerate() {
        let page_id = alloc();
        let content_id = alloc();
        let image_id = alloc();
        page_ids.push(page_id);
        included_rel_paths.push(img.rel_path.clone());

        let mut xobj = pdf.image_xobject(image_id, &img.jpeg_bytes);
        xobj.filter(Filter::DctDecode);
        xobj.width(img.encoded_width as i32);
        xobj.height(img.encoded_height as i32);
        xobj.color_space().device_rgb();
        xobj.bits_per_component(8);
        xobj.finish();

        let (page_w, page_h) = if img.encoded_width > img.encoded_height {
            (842.0f32, 595.0f32)
        } else {
            (595.0f32, 842.0f32)
        };
        let margin = 28.0f32;
        let usable_w = page_w - 2.0 * margin;
        let has_note = img.note.is_some();
        let header_h = if has_note { 66.0f32 } else { 50.0f32 };
        let header_y = page_h - margin - header_h;

        let max_line_chars = ((usable_w - 20.0) / 5.7).floor().max(40.0) as usize;
        let title_line = truncate_ascii(
            &format!("[Image {}/{}]  File: {}", idx + 1, total, img.filename),
            max_line_chars,
        );
        let path_line = truncate_ascii(&format!("Path: {}", img.rel_path), max_line_chars);

        let mut content = Content::new();

        content.set_fill_rgb(0.95, 0.96, 0.98);
        content.rect(margin, header_y, usable_w, header_h);
        content.fill_nonzero();

        content.set_stroke_rgb(0.80, 0.84, 0.89);
        content.set_line_width(0.75);
        content.rect(margin, header_y, usable_w, header_h);
        content.stroke();

        content.set_fill_rgb(0.09, 0.12, 0.17);
        content.begin_text();
        content.set_font(Name(b"F2"), 11.0);
        content.next_line(margin + 10.0, header_y + header_h - 18.0);
        content.show(Str(title_line.as_bytes()));
        content.set_font(Name(b"F3"), 9.5);
        content.next_line(0.0, -16.0);
        content.show(Str(path_line.as_bytes()));
        if let Some(ref note) = img.note {
            let note_line = truncate_ascii(&format!("Note: {}", note), max_line_chars + 10);
            content.set_font(Name(b"F1"), 9.0);
            content.next_line(0.0, -15.0);
            content.show(Str(note_line.as_bytes()));
        }
        content.end_text();

        let gap = 14.0f32;
        let avail_w = usable_w;
        let avail_h = (header_y - gap - margin).max(60.0);
        let img_w = img.encoded_width as f32;
        let img_h = img.encoded_height as f32;
        let scale = (avail_w / img_w).min(avail_h / img_h);
        let draw_w = img_w * scale;
        let draw_h = img_h * scale;
        let draw_x = margin + (avail_w - draw_w) * 0.5;
        let draw_y = margin + (avail_h - draw_h) * 0.5;

        content.save_state();
        content.transform([draw_w, 0.0, 0.0, draw_h, draw_x, draw_y]);
        content.x_object(Name(b"Im0"));
        content.restore_state();

        let content_bytes = content.finish();
        pdf.stream(content_id, &content_bytes);

        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, page_w, page_h));
        page.parent(pages_id);
        page.contents(content_id);
        {
            let mut resources = page.resources();
            resources.x_objects().pair(Name(b"Im0"), image_id);
            let mut fonts = resources.fonts();
            fonts.pair(Name(b"F1"), font_reg_id);
            fonts.pair(Name(b"F2"), font_bold_id);
            fonts.pair(Name(b"F3"), font_mono_id);
        }
        page.finish();
    }

    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(page_ids.len() as i32);
    pdf.catalog(catalog_id).pages(pages_id);

    let pdf_bytes = pdf.finish();
    fs::write(&out_path, &pdf_bytes)
        .map_err(|e| format!("Failed writing {}: {}", out_path.display(), e))?;

    let canonical_out = dunce::canonicalize(&out_path).unwrap_or(out_path);
    Ok(VisualBundleResult {
        pdf_path: canonical_out,
        image_count: total,
        pdf_bytes: pdf_bytes.len() as u64,
        included_rel_paths,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use tempfile::tempdir;

    #[test]
    fn test_generate_visual_bundle_pdf_and_preview() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("outputs/plots")).unwrap();

        let png_path = root.join("outputs/plots/loss_curve.png");
        let mut small_img = RgbaImage::from_pixel(320, 200, Rgba([25, 110, 210, 180]));
        small_img.put_pixel(10, 10, Rgba([255, 255, 255, 255]));
        DynamicImage::ImageRgba8(small_img)
            .save_with_format(&png_path, ImageFormat::Png)
            .unwrap();

        let jpg_path = root.join("outputs/plots/huge_chart.jpg");
        let huge_img = RgbImage::from_pixel(2400, 1200, Rgb([40, 180, 120]));
        DynamicImage::ImageRgb8(huge_img)
            .save_with_format(&jpg_path, ImageFormat::Jpeg)
            .unwrap();

        let (data_url, sz) = encode_image_preview_data_url(&png_path, 800).unwrap();
        assert!(data_url.starts_with("data:image/jpeg;base64,"));
        assert!(sz > 0);

        let items = vec![
            VisualBundleItem {
                abs_path: png_path,
                rel_path: "outputs/plots/loss_curve.png".into(),
                note: Some("Validation loss across 50 epochs".into()),
            },
            VisualBundleItem {
                abs_path: jpg_path,
                rel_path: "outputs/plots/huge_chart.jpg".into(),
                note: None,
            },
        ];

        let res = generate_visual_bundle_pdf(root, &items, None, VisualBundleOptions::default())
            .unwrap();
        assert_eq!(res.image_count, 2);
        assert!(res.pdf_path.is_file());
        assert!(res.pdf_bytes > 500);

        let raw = fs::read(&res.pdf_path).unwrap();
        assert!(raw.starts_with(b"%PDF-"));
        let text_lossy = String::from_utf8_lossy(&raw);
        assert!(text_lossy.contains("[Image 1/2]  File: loss_curve.png"));
        assert!(text_lossy.contains("Path: outputs/plots/loss_curve.png"));
        assert!(text_lossy.contains("Note: Validation loss across 50 epochs"));
        assert!(text_lossy.contains("[Image 2/2]  File: huge_chart.jpg"));
    }

    #[test]
    fn test_attached_images_index_formatting() {
        let idx = format_attached_images_index(
            &[
                "outputs/plots/loss_curve.png".into(),
                "docs/ui.webp".into(),
            ],
            "VisualBundle.pdf",
        );
        assert!(idx.contains("ATTACHED IMAGES (VISUAL BUNDLE: VisualBundle.pdf)"));
        assert!(idx.contains("[Image 1/2] Path: outputs/plots/loss_curve.png"));
        assert!(idx.contains("[Image 2/2] Path: docs/ui.webp"));
    }
}
