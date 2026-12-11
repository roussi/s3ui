use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use async_zip::base::read::mem::ZipFileReader;
use futures_lite::{future::block_on, io::AsyncReadExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const MAX_COLUMNS: usize = 256;
const MAX_ROWS: usize = 50_000;
const MAX_CELLS: usize = 250_000;
const XML_LIMIT: u64 = 16 * 1024 * 1024;
const MAX_WORKSHEETS: usize = 32;

#[derive(Serialize)]
pub struct Sheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Arc<str>>>,
    pub truncated: bool,
}

pub struct Workbook {
    pub sheets: Vec<Sheet>,
    pub more_sheets: bool,
    pub excel: bool,
}

pub fn delimited(source: &str, tab_separated: bool, truncated: bool) -> Result<Workbook> {
    let delimiter = if tab_separated {
        b'\t'
    } else {
        detect_delimiter(source)
    };
    let mut reader = delimited_reader(source, delimiter);
    let mut record = csv::StringRecord::new();
    let mut rows = Vec::new();
    let mut columns = 0;
    let mut cells = 0;
    let mut limited = truncated;
    while reader.read_record(&mut record)? {
        // A byte-range preview can end inside a quoted field or a record.
        if truncated && reader.position().byte() >= source.len() as u64 {
            break;
        }
        let width = record.len().min(MAX_COLUMNS);
        columns = columns.max(width);
        if rows.len() > MAX_ROWS || cells + width > MAX_CELLS {
            limited = true;
            break;
        }
        limited |= record.len() > MAX_COLUMNS;
        cells += width;
        rows.push(
            record
                .iter()
                .take(width)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
    }
    let mut rows = rows.into_iter();
    let mut headers = rows.next().unwrap_or_default();
    headers.resize(columns, String::new());
    for (index, label) in headers.iter_mut().enumerate() {
        if label.trim().is_empty() {
            *label = format!("Column {}", index + 1);
        }
    }
    Ok(Workbook {
        sheets: vec![Sheet {
            name: String::new(),
            headers,
            rows: rows
                .map(|row| row.into_iter().map(Arc::<str>::from).collect())
                .collect(),
            truncated: limited,
        }],
        more_sheets: false,
        excel: false,
    })
}

fn delimited_reader(source: &str, delimiter: u8) -> csv::Reader<&[u8]> {
    csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(source.as_bytes())
}

fn detect_delimiter(source: &str) -> u8 {
    (*b"\t;|,")
        .into_iter()
        .max_by_key(|&delimiter| {
            let mut reader = delimited_reader(source, delimiter);
            let mut sample = reader.records().take(24).filter_map(Result::ok);
            let width = sample.next().map_or(0, |row| row.len());
            if width < 2 {
                return (0, 0);
            }
            (1 + sample.filter(|row| row.len() == width).count(), width)
        })
        .unwrap_or(b',')
}

pub fn excel(source: Vec<u8>) -> Result<Workbook> {
    block_on(read_excel(source))
}

async fn read_excel(source: Vec<u8>) -> Result<Workbook> {
    let zip = ZipFileReader::new(source)
        .await
        .context("Couldn’t open the Excel workbook.")?;
    let expanded = zip
        .file()
        .entries()
        .iter()
        .filter(|entry| {
            entry
                .filename()
                .as_str()
                .is_ok_and(|name| name.ends_with(".xml"))
        })
        .fold(0u64, |total, entry| {
            total.saturating_add(entry.uncompressed_size())
        });
    ensure!(
        expanded <= 64 * 1024 * 1024,
        "This Excel workbook is too large to preview."
    );
    let package: Relationships = read_xml(&zip, "_rels/.rels")
        .await?
        .context("The workbook is missing its package relationships.")?;
    let office = package
        .links
        .iter()
        .find(|link| link.kind.ends_with("/officeDocument"))
        .context("The workbook has no Excel document.")?;
    let workbook_path = resolve_part("", &office.target).context("Invalid Excel document path.")?;
    let (parent, name) = workbook_path
        .rsplit_once('/')
        .unwrap_or(("", &workbook_path));
    let relationships_path = format!(
        "{}_rels/{name}.rels",
        if parent.is_empty() {
            String::new()
        } else {
            format!("{parent}/")
        }
    );
    let links: Relationships = read_xml(&zip, &relationships_path)
        .await?
        .context("The workbook is missing its worksheet relationships.")?;
    let names: WorkbookXml = read_xml(&zip, &workbook_path)
        .await?
        .context("The workbook is empty.")?;
    let strings = match links
        .links
        .iter()
        .find(|link| link.kind.ends_with("/sharedStrings"))
        .and_then(|link| resolve_part(parent, &link.target))
    {
        Some(path) => {
            read_xml::<Strings>(&zip, &path)
                .await?
                .unwrap_or_default()
                .items
        }
        None => Vec::new(),
    };
    let strings: Vec<_> = strings
        .into_iter()
        .map(|text| Arc::<str>::from(text.into_string()))
        .collect();
    let by_id: HashMap<_, _> = links
        .links
        .iter()
        .filter(|link| !link.external && link.kind.ends_with("/worksheet"))
        .map(|link| (link.id.as_str(), link.target.as_str()))
        .collect();
    let mut sheets = Vec::new();
    let mut budget = MAX_CELLS;
    let mut more_sheets = false;
    for sheet in names.sheets.items {
        let Some(path) = by_id
            .get(sheet.id.as_str())
            .and_then(|target| resolve_part(parent, target))
        else {
            continue;
        };
        if sheets.len() == MAX_WORKSHEETS || budget == 0 {
            more_sheets = true;
            break;
        }
        let data: Worksheet = read_xml(&zip, &path)
            .await?
            .context("A worksheet is missing from this workbook.")?;
        let (sheet, used) = to_sheet(sheet.name, data, &strings, budget);
        budget -= used;
        sheets.push(sheet);
    }
    ensure!(
        !sheets.is_empty(),
        "This workbook has no worksheets to preview."
    );
    Ok(Workbook {
        sheets,
        more_sheets,
        excel: true,
    })
}

fn resolve_part(parent: &str, path: &str) -> Option<String> {
    let mut parts: Vec<_> = if path.starts_with('/') || parent.is_empty() {
        Vec::new()
    } else {
        parent.split('/').collect()
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part if !part.contains([':', '\\']) => parts.push(part),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

async fn read_xml<T: serde::de::DeserializeOwned>(
    zip: &ZipFileReader,
    path: &str,
) -> Result<Option<T>> {
    let Some((index, entry)) = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.filename().as_str().ok() == Some(path))
    else {
        return Ok(None);
    };
    ensure!(
        entry.uncompressed_size() <= XML_LIMIT,
        "This Excel workbook is too large to preview."
    );
    let mut xml = Vec::new();
    zip.reader_without_entry(index)
        .await?
        .take(XML_LIMIT + 1)
        .read_to_end(&mut xml)
        .await?;
    ensure!(
        xml.len() as u64 <= XML_LIMIT,
        "This Excel workbook is too large to preview."
    );
    quick_xml::de::from_reader(xml.as_slice())
        .map(Some)
        .context("Couldn’t read the Excel workbook.")
}

fn to_sheet(name: String, data: Worksheet, strings: &[Arc<str>], budget: usize) -> (Sheet, usize) {
    let mut rows = Vec::new();
    let mut width = 0;
    let mut used = 0;
    let mut truncated = false;
    for row in data.data.rows {
        let index = row.index.unwrap_or(rows.len() + 1).saturating_sub(1);
        if index >= MAX_ROWS || used >= budget {
            truncated = true;
            break;
        }
        if index < rows.len() {
            continue;
        }
        let mut cells = Vec::new();
        for cell in row.cells {
            let column = cell
                .reference
                .as_deref()
                .and_then(column_index)
                .unwrap_or(cells.len());
            if column >= MAX_COLUMNS || column + 1 > budget - used {
                truncated = true;
                continue;
            }
            if cells.len() <= column {
                cells.resize(column + 1, Arc::from(""));
            }
            cells[column] = match cell.kind.as_str() {
                "s" => cell
                    .value
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| strings.get(index))
                    .cloned()
                    .unwrap_or_default(),
                "inlineStr" => cell.inline.into_string().into(),
                "b" => {
                    if cell.value == "1" {
                        "TRUE".into()
                    } else {
                        "FALSE".into()
                    }
                }
                _ => cell.value.into(),
            };
        }
        used += cells.len();
        width = width.max(cells.len());
        rows.resize_with(index, Vec::new);
        rows.push(cells);
    }
    let headers = (0..width).map(column_name).collect();
    (
        Sheet {
            name,
            headers,
            rows,
            truncated,
        },
        used,
    )
}

fn column_index(reference: &str) -> Option<usize> {
    reference
        .bytes()
        .take_while(u8::is_ascii_uppercase)
        .try_fold(0usize, |value, letter| {
            value
                .checked_mul(26)?
                .checked_add(usize::from(letter - b'A' + 1))
        })?
        .checked_sub(1)
}

fn column_name(mut index: usize) -> String {
    let mut backward = Vec::new();
    loop {
        backward.push(char::from(b'A' + (index % 26) as u8));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    backward.into_iter().rev().collect()
}

#[derive(Deserialize)]
struct Relationships {
    #[serde(rename = "Relationship", default)]
    links: Vec<Relationship>,
}

#[derive(Deserialize)]
struct Relationship {
    #[serde(rename = "@Id")]
    id: String,
    #[serde(rename = "@Target")]
    target: String,
    #[serde(rename = "@Type")]
    kind: String,
    #[serde(rename = "@TargetMode", default, deserialize_with = "external_target")]
    external: bool,
}

fn external_target<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(String::deserialize(deserializer)?.eq_ignore_ascii_case("external"))
}

#[derive(Deserialize)]
struct WorkbookXml {
    sheets: SheetNames,
}

#[derive(Deserialize)]
struct SheetNames {
    #[serde(rename = "sheet", default)]
    items: Vec<SheetName>,
}

#[derive(Deserialize)]
struct SheetName {
    #[serde(rename = "@name")]
    name: String,
    #[serde(rename = "@id")]
    id: String,
}

#[derive(Default, Deserialize)]
struct Strings {
    #[serde(rename = "si", default)]
    items: Vec<RichText>,
}

#[derive(Default, Deserialize)]
struct RichText {
    #[serde(rename = "t", default)]
    text: String,
    #[serde(rename = "r", default)]
    runs: Vec<TextRun>,
}

impl RichText {
    fn into_string(self) -> String {
        if self.runs.is_empty() {
            self.text
        } else {
            self.runs.into_iter().map(|run| run.text).collect()
        }
    }
}

#[derive(Deserialize)]
struct TextRun {
    #[serde(rename = "t", default)]
    text: String,
}

#[derive(Deserialize)]
struct Worksheet {
    #[serde(rename = "sheetData", default)]
    data: SheetData,
}

#[derive(Default, Deserialize)]
struct SheetData {
    #[serde(rename = "row", default)]
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "@r")]
    index: Option<usize>,
    #[serde(rename = "c", default)]
    cells: Vec<Cell>,
}

#[derive(Deserialize)]
struct Cell {
    #[serde(rename = "@r")]
    reference: Option<String>,
    #[serde(rename = "@t", default)]
    kind: String,
    #[serde(rename = "v", default)]
    value: String,
    #[serde(rename = "is", default)]
    inline: RichText,
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_zip::{Compression, ZipEntryBuilder, base::write::ZipFileWriter};

    fn values(row: &[Arc<str>]) -> Vec<&str> {
        row.iter().map(AsRef::as_ref).collect()
    }

    #[test]
    fn previews_semicolon_csv_with_quoted_and_partial_records() -> Result<()> {
        let workbook = delimited(
            "code;name;note\n001;\"Paris; France\";\"line 1\nline 2\"\n002;partial",
            false,
            true,
        )?;
        let sheet = &workbook.sheets[0];
        assert_eq!(sheet.headers, ["code", "name", "note"]);
        assert_eq!(
            values(&sheet.rows[0]),
            ["001", "Paris; France", "line 1\nline 2"]
        );
        assert_eq!(sheet.rows.len(), 1);
        assert!(sheet.truncated);
        Ok(())
    }

    #[test]
    fn previews_excel_sheet_order_shared_strings_and_sparse_cells() -> Result<()> {
        let parts = [
            (
                "_rels/.rels",
                r#"<Relationships><Relationship Id="main" Type="https://example/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="https://example/relationships"><sheets><sheet name="Summary" sheetId="1" r:id="summary"/><sheet name="Details" sheetId="2" r:id="details"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="details" Type="https://example/worksheet" Target="/xl/worksheets/details.xml"/><Relationship Id="summary" Type="https://example/worksheet" Target="worksheets/summary.xml"/><Relationship Id="strings" Type="https://example/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst><si><r><t>North</t></r><r><t xml:space="preserve"> region</t></r></si></sst>"#,
            ),
            (
                "xl/worksheets/summary.xml",
                r#"<worksheet><sheetData><row r="2"><c r="B2" t="s"><v>0</v></c><c r="C2"><f>4+2</f><v>6</v></c></row></sheetData></worksheet>"#,
            ),
            (
                "xl/worksheets/details.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Inventory</t></is></c><c r="B1" t="b"><v>1</v></c></row></sheetData></worksheet>"#,
            ),
        ];
        let bytes = block_on(async {
            let mut writer = ZipFileWriter::new(Vec::new());
            for (name, data) in parts {
                writer
                    .write_entry_whole(
                        ZipEntryBuilder::new(name.into(), Compression::Deflate),
                        data.as_bytes(),
                    )
                    .await?;
            }
            writer.close().await
        })?;
        let workbook = excel(bytes)?;
        assert_eq!(workbook.sheets.len(), 2);
        let summary = &workbook.sheets[0];
        assert_eq!(summary.name, "Summary");
        assert_eq!(summary.headers, ["A", "B", "C"]);
        assert!(summary.rows[0].is_empty());
        assert_eq!(values(&summary.rows[1]), ["", "North region", "6"]);
        assert_eq!(values(&workbook.sheets[1].rows[0]), ["Inventory", "TRUE"]);
        Ok(())
    }
}
