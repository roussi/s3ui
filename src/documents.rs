use anyhow::{Context, Result, ensure};
use async_zip::base::read::mem::ZipFileReader;
use futures_lite::{future::block_on, io::AsyncReadExt};
use quick_xml::{Reader, escape::resolve_predefined_entity, events::Event};

const XML_LIMIT: u64 = 16 * 1024 * 1024;

pub fn extract(source: Vec<u8>, format: &str, limit: usize) -> Result<(String, bool)> {
    let docx = format == "docx";
    let part = if docx {
        "word/document.xml"
    } else {
        "content.xml"
    };
    let xml = block_on(async move {
        let zip = ZipFileReader::new(source).await?;
        let (index, entry) = zip
            .file()
            .entries()
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.filename().as_str().ok() == Some(part))
            .context("The document has no readable text body.")?;
        ensure!(
            entry.uncompressed_size() <= XML_LIMIT,
            "The document is too large to preview."
        );
        let mut xml = Vec::new();
        zip.reader_without_entry(index)
            .await?
            .take(XML_LIMIT + 1)
            .read_to_end(&mut xml)
            .await?;
        ensure!(
            xml.len() as u64 <= XML_LIMIT,
            "The document is too large to preview."
        );
        Ok::<_, anyhow::Error>(xml)
    })?;
    let mut reader = Reader::from_reader(xml.as_slice());
    let mut text = String::new();
    let mut depth = 0u32;
    while text.len() <= limit {
        match reader.read_event()? {
            Event::Start(tag) => {
                if depth > 0
                    || (docx && tag.local_name().as_ref() == "t")
                    || (!docx && matches!(tag.local_name().as_ref(), "p" | "h"))
                {
                    depth += 1;
                }
            }
            Event::End(tag) => {
                depth = depth.saturating_sub(1);
                if matches!(tag.local_name().as_ref(), "p" | "h") {
                    text.push('\n');
                }
            }
            Event::Empty(tag) if matches!(tag.local_name().as_ref(), "br" | "line-break") => {
                text.push('\n')
            }
            Event::Empty(tag) if tag.local_name().as_ref() == "tab" => text.push('\t'),
            Event::Empty(tag) if !docx && tag.local_name().as_ref() == "s" => text.push(' '),
            Event::Text(value) if depth > 0 => text.push_str(&value.xml10_content()),
            Event::CData(value) if depth > 0 => text.push_str(&value),
            Event::GeneralRef(reference) if depth > 0 => {
                if let Some(character) = reference.resolve_char_ref()? {
                    text.push(character);
                } else if let Some(entity) = resolve_predefined_entity(&reference) {
                    text.push_str(entity);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let truncated = text.len() > limit;
    text.truncate(text.floor_char_boundary(limit.min(text.len())));
    Ok((text, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_zip::{Compression, ZipEntryBuilder, base::write::ZipFileWriter};

    #[test]
    fn extracts_searchable_text_from_word_and_opendocument() -> Result<()> {
        for (format, part, xml) in [
            (
                "docx",
                "word/document.xml",
                r#"<w:document xmlns:w="urn:test-word"><w:body><w:p><w:r><w:t>Paris &amp; Lyon</w:t></w:r><w:r><w:tab/><w:t>été</w:t></w:r></w:p></w:body></w:document>"#,
            ),
            (
                "odt",
                "content.xml",
                r#"<office:document-content xmlns:office="urn:test-office" xmlns:text="urn:test-text"><office:body><text:p>Paris &amp; Lyon<text:tab/><text:span>été</text:span></text:p></office:body></office:document-content>"#,
            ),
        ] {
            let bytes = block_on(async {
                let mut writer = ZipFileWriter::new(Vec::new());
                writer
                    .write_entry_whole(
                        ZipEntryBuilder::new(part.into(), Compression::Deflate),
                        xml.as_bytes(),
                    )
                    .await?;
                writer.close().await
            })?;
            let (text, truncated) = extract(bytes, format, 64 * 1024)?;
            assert_eq!(text, "Paris & Lyon\tété\n");
            assert!(!truncated);
        }
        Ok(())
    }
}
