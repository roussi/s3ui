#[path = "preview/sheet.rs"]
pub mod spreadsheet;
pub mod storage;

#[cfg(feature = "web")]
pub mod documents;

use anyhow::{Context, Result, ensure};

pub fn decode_text(source: &[u8], truncated: bool) -> Result<String> {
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
