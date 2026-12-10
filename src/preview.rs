use std::{io::Cursor, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use gpui::RenderImage;
use image::{Frame, ImageDecoder, ImageReader, RgbaImage};

pub const TEXT_LIMIT: usize = 64 * 1024;
const FILE_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Image,
    Pdf,
    Text,
    Delimited { tab_separated: bool },
    Excel,
    Office(&'static str),
}

impl Format {
    pub fn from_name(name: &str) -> Option<Self> {
        let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "ico" => Self::Image,
            "pdf" if cfg!(target_os = "macos") => Self::Pdf,
            "csv" => Self::Delimited {
                tab_separated: false,
            },
            "tsv" => Self::Delimited {
                tab_separated: true,
            },
            "xlsx" | "xlsm" => Self::Excel,
            "txt" | "md" | "markdown" | "json" | "jsonl" | "ndjson" | "xml" | "yaml" | "yml"
            | "toml" | "ini" | "log" | "sql" | "html" | "htm" | "css" | "js" | "ts" | "py"
            | "rs" | "sh" | "svg" => Self::Text,
            "docx" if cfg!(target_os = "macos") => Self::Office("docx"),
            "doc" if cfg!(target_os = "macos") => Self::Office("doc"),
            "rtf" if cfg!(target_os = "macos") => Self::Office("rtf"),
            "odt" if cfg!(target_os = "macos") => Self::Office("odt"),
            _ => return None,
        })
    }

    pub fn limit(self) -> usize {
        match self {
            Self::Text => TEXT_LIMIT,
            Self::Delimited { .. } => 4 * 1024 * 1024,
            _ => FILE_LIMIT,
        }
    }

    pub fn allows_partial(self) -> bool {
        matches!(self, Self::Text | Self::Delimited { .. })
    }
}

pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    fn from_bgra(pixels: RgbaImage) -> Self {
        let (width, height) = pixels.dimensions();
        Self {
            image: Arc::new(RenderImage::new([Frame::new(pixels)])),
            width,
            height,
        }
    }
}

pub enum Content {
    Workbook(Workbook),
    Image(Picture),
    Pdf {
        source: Arc<[u8]>,
        pages: usize,
        first: Picture,
    },
    Text {
        text: String,
        truncated: bool,
        extracted: bool,
    },
}

pub fn decode(format: Format, mut source: Vec<u8>) -> Result<Content> {
    let truncated = source.len() > format.limit();
    ensure!(
        !truncated || format.allows_partial(),
        "This file is too large to preview."
    );
    source.truncate(format.limit());
    match format {
        Format::Delimited { tab_separated } => Ok(Content::Workbook(sheet::delimited(
            &decode_text(&source, truncated)?,
            tab_separated,
            truncated,
        )?)),
        Format::Excel => Ok(Content::Workbook(sheet::excel(source)?)),
        Format::Image => Ok(Content::Image(decode_image(&source)?)),
        Format::Pdf => {
            let (first, pages) = pdf_page(&source, 0)?;
            Ok(Content::Pdf {
                source: source.into(),
                pages,
                first,
            })
        }
        Format::Text => Ok(Content::Text {
            text: decode_text(&source, truncated)?,
            truncated,
            extracted: false,
        }),
        Format::Office(kind) => {
            let mut text = office_text(kind, &source)?;
            let truncated = text.len() > TEXT_LIMIT;
            text.truncate(TEXT_LIMIT);
            Ok(Content::Text {
                text: decode_text(&text, truncated)?,
                truncated,
                extracted: true,
            })
        }
    }
}

fn decode_image(source: &[u8]) -> Result<Picture> {
    let mut reader = ImageReader::new(Cursor::new(source)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        u64::from(width) * u64::from(height) <= 16_777_216,
        "This image is too large to preview."
    );
    let orientation = decoder.orientation()?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Picture::from_bgra(pixels))
}

fn decode_text(source: &[u8], truncated: bool) -> Result<String> {
    let source = source.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(source);
    let text = if let Some((bom, rest)) = source.split_at_checked(2)
        && matches!(bom, [0xff, 0xfe] | [0xfe, 0xff])
    {
        ensure!(
            truncated || rest.len() % 2 == 0,
            "This file has invalid UTF-16 text."
        );
        let words = rest.as_chunks::<2>().0.iter().map(|p| {
            if bom[0] == 0xff {
                u16::from_le_bytes([p[0], p[1]])
            } else {
                u16::from_be_bytes([p[0], p[1]])
            }
        });
        String::from_utf16_lossy(&words.collect::<Vec<_>>())
    } else {
        match std::str::from_utf8(source) {
            Ok(valid) => valid.to_owned(),
            Err(error) if truncated && error.error_len().is_none() => {
                std::str::from_utf8(&source[..error.valid_up_to()])?.to_owned()
            }
            Err(error) => return Err(error).context("This file is not UTF-8 or UTF-16 text."),
        }
    };
    ensure!(!text.contains('\0'), "This file contains binary data.");
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[cfg(target_os = "macos")]
fn office_text(kind: &str, source: &[u8]) -> Result<Vec<u8>> {
    use std::{
        io::{Read, Write},
        process::{Command, Stdio},
    };

    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(source)?;
    let mut child = Command::new("/usr/bin/textutil")
        .args(["-convert", "txt", "-stdout", "-noload", "-format", kind])
        .arg(file.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .context("Could not read the document preview.")?
        .take(TEXT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes);
    if result.is_err() || bytes.len() > TEXT_LIMIT {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(
        status.success() || bytes.len() > TEXT_LIMIT,
        "Could not read the document's text."
    );
    Ok(bytes)
}

#[cfg(not(target_os = "macos"))]
fn office_text(_: &str, _: &[u8]) -> Result<Vec<u8>> {
    anyhow::bail!("Document previews are unavailable on this platform.")
}

#[cfg(target_os = "macos")]
pub fn pdf_page(source: &[u8], index: usize) -> Result<(Picture, usize)> {
    unsafe extern "C" {
        fn s3ui_pdf_page(
            source: *const u8,
            length: usize,
            index: usize,
            pixels: *mut u8,
            edge: usize,
            width: *mut usize,
            height: *mut usize,
            pages: *mut usize,
        ) -> bool;
    }

    const EDGE: usize = 2048;
    let mut pixels = vec![0; EDGE * EDGE * 4];
    let (mut width, mut height, mut pages) = (0, 0, 0);
    // The native renderer borrows both buffers and limits output to EDGE squared pixels.
    let rendered = unsafe {
        s3ui_pdf_page(
            source.as_ptr(),
            source.len(),
            index,
            pixels.as_mut_ptr(),
            EDGE,
            &mut width,
            &mut height,
            &mut pages,
        )
    };
    ensure!(rendered, "This PDF may be damaged or password-protected.");
    pixels.truncate(width * height * 4);
    pixels.shrink_to_fit();
    let bitmap = RgbaImage::from_raw(width as u32, height as u32, pixels)
        .context("Could not render the PDF page.")?;
    Ok((Picture::from_bgra(bitmap), pages))
}

#[cfg(not(target_os = "macos"))]
pub fn pdf_page(_: &[u8], _: usize) -> Result<(Picture, usize)> {
    anyhow::bail!("PDF previews are unavailable on this platform.")
}

#[cfg(target_os = "macos")]
pub fn find_pdf_pages(source: &[u8], query: &str, page_count: usize) -> Vec<usize> {
    unsafe extern "C" {
        fn s3ui_pdf_find(
            source: *const u8,
            length: usize,
            query: *const u8,
            query_length: usize,
            matches: *mut usize,
            capacity: usize,
        ) -> usize;
    }

    let mut pages = vec![0; page_count];
    // Both input buffers and the page result array remain valid throughout the call.
    let count = unsafe {
        s3ui_pdf_find(
            source.as_ptr(),
            source.len(),
            query.as_ptr(),
            query.len(),
            pages.as_mut_ptr(),
            pages.len(),
        )
    };
    pages.truncate(count);
    pages
}

#[cfg(not(target_os = "macos"))]
pub fn find_pdf_pages(_: &[u8], _: &str, _: usize) -> Vec<usize> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_preview_preserves_utf8_at_the_size_limit() -> Result<()> {
        let mut source = vec![b'a'; TEXT_LIMIT - 1];
        source.extend_from_slice("é".as_bytes());
        let Content::Text {
            text,
            truncated,
            extracted,
        } = decode(Format::Text, source)?
        else {
            panic!("expected a text preview");
        };
        assert_eq!(text.len(), TEXT_LIMIT - 1);
        assert!(truncated);
        assert!(!extracted);
        assert!(decode(Format::Text, vec![b'a', 0, b'b']).is_err());
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn extracts_rtf_text_as_plain_text() -> Result<()> {
        let Content::Text {
            text,
            truncated,
            extracted,
        } = decode(
            Format::Office("rtf"),
            br"{\rtf1 Preview \b sample\b0 .}".to_vec(),
        )?
        else {
            panic!("expected an extracted text preview");
        };
        assert_eq!(text.trim(), "Preview sample.");
        assert!(!truncated);
        assert!(extracted);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pdf_content_fills_the_preview_at_render_resolution() -> Result<()> {
        use std::fmt::Write;

        let marks = "0 0 0 rg 10 70 20 20 re f BT /F1 9 Tf 10 30 Td (Find me) Tj ET\n";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
            &format!("<< /Length {} >>\nstream\n{marks}endstream", marks.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1)?;
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            writeln!(pdf, "{offset:010} 00000 n ")?;
        }
        write!(
            pdf,
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
        )?;

        let (page, pages) = pdf_page(pdf.as_bytes(), 0)?;
        assert_eq!(pages, 1);
        assert_eq!(page.width, page.height);
        let pixels = page.image.as_bytes(0).context("missing preview pixels")?;
        let edge = page.width as usize;
        let offset = 4 * (edge * (edge / 5) + edge / 5);
        assert_eq!(&pixels[offset..offset + 4], &[0, 0, 0, 255]);
        assert_eq!(find_pdf_pages(pdf.as_bytes(), "find ME", pages), [0]);
        assert!(find_pdf_pages(pdf.as_bytes(), "missing", pages).is_empty());
        Ok(())
    }
}
mod sheet;

pub use sheet::{Sheet, Workbook};
