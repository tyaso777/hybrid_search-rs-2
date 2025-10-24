use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, Cursor, Read};
use std::path::{Path, PathBuf};

use chrono::Utc;
use once_cell::sync::Lazy;
use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::ZipArchive;

use crate::document::{
    AttachmentInfo, Document, DocumentMetadata, DocumentReaderInfo, EncodingDetectionStrategyInfo,
    ExtractionStrategies, HierarchyConsistency, ParentInfo, SegmentStructInfo, StructureElement,
    StructureElementMetadata, StructureExtractionStrategyInfo, TextSegment,
};

#[derive(Debug, Error)]
pub enum ReaderError {
    #[error("failed to read file: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid text encoding")]
    InvalidEncoding,
    #[error("format error: {0}")]
    Format(String),
}

pub trait EncodingDetectionStrategy: Send + Sync {
    fn detect(&self, bytes: &[u8]) -> Result<(String, EncodingDetectionStrategyInfo), ReaderError>;
}

pub trait StructureExtractionStrategy: Send + Sync {
    fn extract(&self, text: &str, file_type: &str) -> StructureExtractionResult;
}

#[derive(Debug, Default)]
pub struct StructureExtractionResult {
    pub segments: Vec<TextSegment>,
    pub elements: Vec<StructureElement>,
    pub info: StructureExtractionStrategyInfo,
}

#[derive(Debug, Default)]
pub struct Utf8EncodingDetectionStrategy;

impl EncodingDetectionStrategy for Utf8EncodingDetectionStrategy {
    fn detect(&self, bytes: &[u8]) -> Result<(String, EncodingDetectionStrategyInfo), ReaderError> {
        if std::str::from_utf8(bytes).is_ok() {
            Ok((
                "utf-8".into(),
                EncodingDetectionStrategyInfo {
                    source: "detected".into(),
                    methods: vec!["utf8".into()],
                    version: 1,
                    consensus_info: None,
                },
            ))
        } else {
            Ok((
                "utf-8".into(),
                EncodingDetectionStrategyInfo {
                    source: "fallback".into(),
                    methods: vec!["utf8-lossy".into()],
                    version: 1,
                    consensus_info: None,
                },
            ))
        }
    }
}

#[derive(Debug, Default)]
pub struct PlainTextStructureStrategy;

impl StructureExtractionStrategy for PlainTextStructureStrategy {
    fn extract(&self, text: &str, file_type: &str) -> StructureExtractionResult {
        let mut segments = Vec::new();
        let mut elements = Vec::new();

        for (idx, raw_line) in text.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }

            let order = idx + 1;
            let struct_path = order.to_string();
            let id = format!("{file_type}-seg-{order}");
            segments.push(TextSegment {
                text: trimmed.to_string(),
                struct_path: struct_path.clone(),
                struct_info: SegmentStructInfo {
                    element_type: "paragraph".into(),
                    label: format!("Paragraph {order}"),
                    id: id.clone(),
                },
                page_info: None,
            });

            elements.push(StructureElement {
                id: id.clone(),
                element_type: "paragraph".into(),
                label: format!("Paragraph {order}"),
                hierarchy_path: struct_path,
                parent_id: None,
                hierarchy_consistency: HierarchyConsistency::default(),
                metadata: StructureElementMetadata {
                    raw_text_patterns: vec![trimmed.to_string()],
                    extraction_strategy: format!("native:{file_type}:plain-text:v1"),
                },
            });
        }

        if segments.is_empty() {
            let id = format!("{file_type}-seg-1");
            segments.push(TextSegment {
                text: text.to_string(),
                struct_path: "1".into(),
                struct_info: SegmentStructInfo {
                    element_type: "paragraph".into(),
                    label: "Paragraph 1".into(),
                    id: id.clone(),
                },
                page_info: None,
            });
            elements.push(StructureElement {
                id,
                element_type: "paragraph".into(),
                label: "Paragraph 1".into(),
                hierarchy_path: "1".into(),
                parent_id: None,
                hierarchy_consistency: HierarchyConsistency::default(),
                metadata: StructureElementMetadata {
                    raw_text_patterns: vec![text.to_string()],
                    extraction_strategy: format!("native:{file_type}:plain-text:v1"),
                },
            });
        }

        StructureExtractionResult {
            segments,
            elements,
            info: StructureExtractionStrategyInfo {
                source: "native".into(),
                methods: vec![format!("paragraph:{file_type}")],
                version: 1,
                consensus_info: None,
            },
        }
    }
}

pub trait DocumentReader {
    fn read(&mut self) -> Result<Document, ReaderError>;
    fn info(&self) -> &DocumentReaderInfo;
}

fn compute_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn build_metadata(path: &Path, bytes: &[u8], file_type: &str) -> DocumentMetadata {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let file_path = path.to_string_lossy().to_string();

    DocumentMetadata {
        file_name,
        file_path,
        file_type: file_type.into(),
        content_hash: compute_hash(bytes),
        file_size: bytes.len(),
        created_at: Utc::now(),
        modified_at: None,
        title_detected: None,
        subject_detected: None,
        language_detected: None,
        charset_declared: None,
    }
}

fn assemble_document(
    path: &Path,
    bytes: &[u8],
    file_type: &str,
    info: &DocumentReaderInfo,
    structure_result: StructureExtractionResult,
    encoding_detected: String,
    encoding_info: EncodingDetectionStrategyInfo,
) -> Document {
    let metadata = build_metadata(path, bytes, file_type);
    Document {
        segments: structure_result.segments,
        structure: structure_result.elements,
        metadata,
        extraction_strategies: ExtractionStrategies {
            structure_extraction_strategy: Some(structure_result.info),
            encoding_detection_strategy: Some(encoding_info),
        },
        encoding_detected,
        attachment_info: AttachmentInfo::default(),
        parent_info: ParentInfo::default(),
        document_reader_info: info.clone(),
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

macro_rules! reader_struct {
    ($name:ident, $id:expr, $version:expr, $handler:expr, $file_type:expr) => {
        pub struct $name {
            file_path: PathBuf,
            info: DocumentReaderInfo,
            structure_strategy: PlainTextStructureStrategy,
            encoding_strategy: Utf8EncodingDetectionStrategy,
        }

        impl $name {
            pub fn new(file_path: PathBuf) -> Self {
                Self {
                    file_path,
                    info: DocumentReaderInfo {
                        factory_id: $id.into(),
                        factory_version: $version,
                        file_type_handler: $handler.into(),
                    },
                    structure_strategy: PlainTextStructureStrategy::default(),
                    encoding_strategy: Utf8EncodingDetectionStrategy::default(),
                }
            }
        }

        impl DocumentReader for $name {
            fn read(&mut self) -> Result<Document, ReaderError> {
                let path = self.file_path.as_path();
                let bytes = fs::read(path)?;
                let (encoding_detected, encoding_info) = self.encoding_strategy.detect(&bytes)?;
                let text = normalize_newlines(&String::from_utf8_lossy(&bytes));
                let structure_result = self.structure_strategy.extract(&text, $file_type);
                Ok(assemble_document(
                    path,
                    &bytes,
                    $file_type,
                    &self.info,
                    structure_result,
                    encoding_detected,
                    encoding_info,
                ))
            }

            fn info(&self) -> &DocumentReaderInfo {
                &self.info
            }
        }
    };
}

reader_struct!(
    PlainTextDocumentReader,
    "plain-text",
    1,
    "text/plain",
    "text"
);

reader_struct!(CsvDocumentReader, "csv", 1, "text/csv", "csv");
reader_struct!(
    MarkdownDocumentReader,
    "markdown",
    1,
    "text/markdown",
    "markdown"
);

pub struct HtmlDocumentReader {
    file_path: PathBuf,
    info: DocumentReaderInfo,
    structure_strategy: PlainTextStructureStrategy,
    encoding_strategy: Utf8EncodingDetectionStrategy,
}

impl HtmlDocumentReader {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            info: DocumentReaderInfo {
                factory_id: "html".into(),
                factory_version: 1,
                file_type_handler: "text/html".into(),
            },
            structure_strategy: PlainTextStructureStrategy::default(),
            encoding_strategy: Utf8EncodingDetectionStrategy::default(),
        }
    }
}

impl DocumentReader for HtmlDocumentReader {
    fn read(&mut self) -> Result<Document, ReaderError> {
        let path = self.file_path.as_path();
        let bytes = fs::read(path)?;
        let (encoding_detected, encoding_info) = self.encoding_strategy.detect(&bytes)?;
        let html = String::from_utf8_lossy(&bytes);
        let text = normalize_newlines(&strip_tags(&html));
        let structure_result = self.structure_strategy.extract(&text, "html");
        Ok(assemble_document(
            path,
            &bytes,
            "html",
            &self.info,
            structure_result,
            encoding_detected,
            encoding_info,
        ))
    }

    fn info(&self) -> &DocumentReaderInfo {
        &self.info
    }
}

pub struct PdfDocumentReader {
    file_path: PathBuf,
    info: DocumentReaderInfo,
    structure_strategy: PlainTextStructureStrategy,
    encoding_strategy: Utf8EncodingDetectionStrategy,
}

impl PdfDocumentReader {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            info: DocumentReaderInfo {
                factory_id: "pdf".into(),
                factory_version: 1,
                file_type_handler: "application/pdf".into(),
            },
            structure_strategy: PlainTextStructureStrategy::default(),
            encoding_strategy: Utf8EncodingDetectionStrategy::default(),
        }
    }
}

impl DocumentReader for PdfDocumentReader {
    fn read(&mut self) -> Result<Document, ReaderError> {
        let path = self.file_path.as_path();
        let bytes = fs::read(path)?;
        let (encoding_detected, encoding_info) = self.encoding_strategy.detect(&bytes)?;
        let text = normalize_newlines(&String::from_utf8_lossy(&bytes));
        let structure_result = self.structure_strategy.extract(&text, "pdf");
        Ok(assemble_document(
            path,
            &bytes,
            "pdf",
            &self.info,
            structure_result,
            encoding_detected,
            encoding_info,
        ))
    }

    fn info(&self) -> &DocumentReaderInfo {
        &self.info
    }
}

pub struct ExcelDocumentReader {
    file_path: PathBuf,
    info: DocumentReaderInfo,
    structure_strategy: PlainTextStructureStrategy,
    encoding_strategy: Utf8EncodingDetectionStrategy,
}

impl ExcelDocumentReader {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            info: DocumentReaderInfo {
                factory_id: "excel".into(),
                factory_version: 1,
                file_type_handler:
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
            },
            structure_strategy: PlainTextStructureStrategy::default(),
            encoding_strategy: Utf8EncodingDetectionStrategy::default(),
        }
    }
}

impl DocumentReader for ExcelDocumentReader {
    fn read(&mut self) -> Result<Document, ReaderError> {
        let path = self.file_path.as_path();
        let bytes = fs::read(path)?;
        let (encoding_detected, encoding_info) = self.encoding_strategy.detect(&bytes)?;
        let mut cursor = Cursor::new(bytes.clone());
        let mut archive =
            ZipArchive::new(&mut cursor).map_err(|e| ReaderError::Format(e.to_string()))?;

        let mut collected = Vec::new();
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| ReaderError::Format(e.to_string()))?;
            if !file.name().ends_with(".xml") {
                continue;
            }
            let mut contents = String::new();
            file.read_to_string(&mut contents)?;
            collected.push(strip_tags(&contents));
        }

        let text = if collected.is_empty() {
            normalize_newlines(&String::from_utf8_lossy(&bytes))
        } else {
            collected.join("\n")
        };

        let structure_result = self.structure_strategy.extract(&text, "excel");
        Ok(assemble_document(
            path,
            &bytes,
            "excel",
            &self.info,
            structure_result,
            encoding_detected,
            encoding_info,
        ))
    }

    fn info(&self) -> &DocumentReaderInfo {
        &self.info
    }
}

pub struct DocxDocumentReader {
    file_path: PathBuf,
    info: DocumentReaderInfo,
    encoding_strategy: Utf8EncodingDetectionStrategy,
}

impl DocxDocumentReader {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            info: DocumentReaderInfo {
                factory_id: "docx".into(),
                factory_version: 1,
                file_type_handler:
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document".into(),
            },
            encoding_strategy: Utf8EncodingDetectionStrategy::default(),
        }
    }
}

impl DocumentReader for DocxDocumentReader {
    fn read(&mut self) -> Result<Document, ReaderError> {
        let path = self.file_path.as_path();
        let bytes = fs::read(path)?;
        let (encoding_detected, encoding_info) = self.encoding_strategy.detect(&bytes)?;
        let mut cursor = Cursor::new(bytes.clone());
        let mut archive =
            ZipArchive::new(&mut cursor).map_err(|e| ReaderError::Format(e.to_string()))?;

        let mut contents = String::new();
        if let Ok(mut file) = archive.by_name("word/document.xml") {
            file.read_to_string(&mut contents)?;
            if let Ok(structure_result) = parse_docx_structure(&contents) {
                return Ok(assemble_document(
                    path,
                    &bytes,
                    "word",
                    &self.info,
                    structure_result,
                    encoding_detected,
                    encoding_info,
                ));
            }
        }

        let text = normalize_newlines(&String::from_utf8_lossy(&bytes));
        let structure_result = PlainTextStructureStrategy::default().extract(&text, "word");
        Ok(assemble_document(
            path,
            &bytes,
            "word",
            &self.info,
            structure_result,
            encoding_detected,
            encoding_info,
        ))
    }

    fn info(&self) -> &DocumentReaderInfo {
        &self.info
    }
}

static TAG_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new("<[^>]+>").unwrap());

fn strip_tags(text: &str) -> String {
    TAG_REGEX.replace_all(text, " ").into_owned()
}

struct DocxParagraph {
    text: String,
    heading_level: Option<u32>,
}

const DOCX_STRATEGY_PREFIX: &str = "native-heading-style";

fn parse_docx_structure(xml: &str) -> Result<StructureExtractionResult, ReaderError> {
    let paragraphs = parse_docx_paragraphs(xml)?;
    let mut segments = Vec::new();
    let mut elements = Vec::new();
    let mut level_counts = vec![0usize; 8];
    let mut heading_ids: HashMap<String, String> = HashMap::new();
    let mut paragraph_children: HashMap<String, usize> = HashMap::new();
    let mut last_heading_path: Option<String> = None;
    let mut root_paragraph_count = 0usize;

    for paragraph in paragraphs {
        let text = paragraph.text.trim();
        if text.is_empty() {
            continue;
        }

        if let Some(level) = paragraph.heading_level {
            let level_index = level.saturating_sub(1) as usize;
            if level_index >= level_counts.len() {
                continue;
            }
            level_counts[level_index] += 1;
            for count in level_counts.iter_mut().skip(level_index + 1) {
                *count = 0;
            }

            let path = counts_to_path(&level_counts, level_index + 1);
            let struct_path = format!("{DOCX_STRATEGY_PREFIX}::{path}");
            let element_id = path_to_id("docx-heading", &path);

            let parent_id = if level_index > 0 {
                let parent_path = counts_to_path(&level_counts, level_index);
                if parent_path.is_empty() {
                    None
                } else {
                    Some(path_to_id("docx-heading", &parent_path))
                }
            } else {
                None
            };

            paragraph_children.insert(path.clone(), 0);
            heading_ids.insert(path.clone(), element_id.clone());
            last_heading_path = Some(path.clone());

            elements.push(StructureElement {
                id: element_id.clone(),
                element_type: "heading".into(),
                label: format!("Heading {path}: {text}"),
                hierarchy_path: struct_path.clone(),
                parent_id,
                hierarchy_consistency: HierarchyConsistency::default(),
                metadata: StructureElementMetadata {
                    raw_text_patterns: vec![text.to_string()],
                    extraction_strategy: format!("{DOCX_STRATEGY_PREFIX}:v1"),
                },
            });

            segments.push(TextSegment {
                text: text.to_string(),
                struct_path: struct_path.clone(),
                struct_info: SegmentStructInfo {
                    element_type: "heading".into(),
                    label: format!("Heading {path}: {text}"),
                    id: element_id,
                },
                page_info: None,
            });

            continue;
        }

        let (path, parent_id) = if let Some(parent_path) = last_heading_path.clone() {
            let entry = paragraph_children.entry(parent_path.clone()).or_insert(0);
            *entry += 1;
            let path = format!("{}.{}", parent_path, *entry);
            let parent_id = heading_ids.get(&parent_path).cloned();
            (path, parent_id)
        } else {
            root_paragraph_count += 1;
            (root_paragraph_count.to_string(), None)
        };

        let struct_path = format!("{DOCX_STRATEGY_PREFIX}::{path}");
        let element_id = path_to_id("docx-paragraph", &path);

        elements.push(StructureElement {
            id: element_id.clone(),
            element_type: "paragraph".into(),
            label: format!("Paragraph {path}: {text}"),
            hierarchy_path: struct_path.clone(),
            parent_id: parent_id.clone(),
            hierarchy_consistency: HierarchyConsistency::default(),
            metadata: StructureElementMetadata {
                raw_text_patterns: vec![text.to_string()],
                extraction_strategy: "native-paragraph:v1".into(),
            },
        });

        segments.push(TextSegment {
            text: text.to_string(),
            struct_path: struct_path.clone(),
            struct_info: SegmentStructInfo {
                element_type: "paragraph".into(),
                label: format!("Paragraph {path}"),
                id: element_id,
            },
            page_info: None,
        });
    }

    Ok(StructureExtractionResult {
        segments,
        elements,
        info: StructureExtractionStrategyInfo {
            source: "docx".into(),
            methods: vec!["native-heading-style".into()],
            version: 1,
            consensus_info: None,
        },
    })
}

fn parse_docx_paragraphs(xml: &str) -> Result<Vec<DocxParagraph>, ReaderError> {
    let mut reader = Reader::from_str(xml);
    reader.trim_text(true);
    let mut buf = Vec::new();
    let mut paragraphs = Vec::new();
    let mut in_paragraph = false;
    let mut current_heading_level: Option<u32> = None;
    let mut current_text = String::new();

    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|e| ReaderError::Format(e.to_string()))?
        {
            Event::Start(ref e) => match e.name().as_ref() {
                b"w:p" => {
                    in_paragraph = true;
                    current_heading_level = None;
                    current_text.clear();
                }
                b"w:pStyle" if in_paragraph => {
                    current_heading_level = style_heading_level(&reader, e.attributes())?;
                }
                _ => {}
            },
            Event::Empty(ref e) => match e.name().as_ref() {
                b"w:pStyle" if in_paragraph => {
                    current_heading_level = style_heading_level(&reader, e.attributes())?;
                }
                b"w:p" => {
                    in_paragraph = false;
                    let text = current_text.trim();
                    if !text.is_empty() {
                        paragraphs.push(DocxParagraph {
                            text: text.to_string(),
                            heading_level: current_heading_level,
                        });
                    }
                    current_text.clear();
                    current_heading_level = None;
                }
                _ => {}
            },
            Event::Text(e) => {
                if in_paragraph {
                    let text = e
                        .unescape()
                        .map_err(|err| ReaderError::Format(err.to_string()))?;
                    current_text.push_str(&text);
                }
            }
            Event::End(ref e) => {
                if e.name().as_ref() == b"w:p" {
                    in_paragraph = false;
                    let text = current_text.trim();
                    if !text.is_empty() {
                        paragraphs.push(DocxParagraph {
                            text: text.to_string(),
                            heading_level: current_heading_level,
                        });
                    }
                    current_text.clear();
                    current_heading_level = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(paragraphs)
}

fn style_heading_level<B: BufRead>(
    reader: &Reader<B>,
    attributes: quick_xml::events::attributes::Attributes<'_>,
) -> Result<Option<u32>, ReaderError> {
    for attr in attributes {
        let attr = attr.map_err(|e| ReaderError::Format(e.to_string()))?;
        if attr.key.as_ref() == b"w:val" || attr.key.as_ref().ends_with(b":val") {
            let value = attr
                .decode_and_unescape_value(reader)
                .map_err(|e| ReaderError::Format(e.to_string()))?;
            if let Some(level) = heading_level_from_style(&value) {
                return Ok(Some(level));
            }
        }
    }
    Ok(None)
}

fn heading_level_from_style(style: &str) -> Option<u32> {
    let trimmed = style.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("heading") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse().ok();
        }
    }
    trimmed.parse().ok()
}

fn counts_to_path(counts: &[usize], len: usize) -> String {
    counts
        .iter()
        .take(len)
        .filter(|count| **count > 0)
        .map(|count| count.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn path_to_id(prefix: &str, path: &str) -> String {
    format!("{}-{}", prefix, path.replace('.', "-"))
}
