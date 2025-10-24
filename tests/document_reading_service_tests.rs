use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Utc;
use hybred_search_rs_2::document::{
    AttachmentInfo, Document, DocumentMetadata, DocumentReaderInfo, EncodingDetectionStrategyInfo,
    ExtractionStrategies, ParentInfo, SegmentStructInfo, StructureExtractionStrategyInfo,
    TextSegment,
};
use hybred_search_rs_2::document_reading_service::{
    CorpusStore, DocumentReadingService, DocumentRecord, FactoryVersionPolicy, ServiceError,
    StoreMetadata,
};
use sha2::{Digest, Sha256};
use tempfile::Builder;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

struct InMemoryCorpusStore {
    documents: Mutex<HashMap<String, DocumentRecord>>,
    metadata: StoreMetadata,
}

impl InMemoryCorpusStore {
    fn new() -> Self {
        Self {
            documents: Mutex::new(HashMap::new()),
            metadata: StoreMetadata {
                current_factory_version: 2,
                factory_version_policy: FactoryVersionPolicy::Latest,
            },
        }
    }

    fn with_policy(policy: FactoryVersionPolicy) -> Self {
        Self {
            metadata: StoreMetadata {
                current_factory_version: 2,
                factory_version_policy: policy,
            },
            ..Self::new()
        }
    }

    fn insert(&self, record: DocumentRecord) {
        let mut guard = self.documents.lock().unwrap();
        guard.insert(record.document.metadata.content_hash.clone(), record);
    }
}

impl CorpusStore for InMemoryCorpusStore {
    fn find_by_content_hash(&self, hash: &str) -> Result<Option<DocumentRecord>, ServiceError> {
        let guard = self.documents.lock().unwrap();
        Ok(guard.get(hash).cloned())
    }

    fn get_metadata(&self) -> Result<StoreMetadata, ServiceError> {
        Ok(self.metadata.clone())
    }
}

fn compute_hash_from_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn compute_hash_from_path(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read path");
    compute_hash_from_bytes(&bytes)
}

fn make_segment(text: &str) -> TextSegment {
    TextSegment {
        text: text.into(),
        struct_path: "1".into(),
        struct_info: SegmentStructInfo {
            element_type: "paragraph".into(),
            label: "Segment".into(),
            id: "seg-1".into(),
        },
        page_info: None,
    }
}

fn make_document(
    text: &str,
    hash: String,
    reader_info: DocumentReaderInfo,
    file_path: impl Into<PathBuf>,
) -> Document {
    let file_path = file_path.into();
    let file_path_string = file_path.to_string_lossy().into_owned();

    Document {
        segments: vec![make_segment(text)],
        structure: Vec::new(),
        metadata: DocumentMetadata {
            file_name: "cached.txt".into(),
            file_path: file_path_string,
            file_type: "text".into(),
            content_hash: hash,
            file_size: text.len(),
            created_at: Utc::now(),
            modified_at: None,
            title_detected: None,
            subject_detected: None,
            language_detected: None,
            charset_declared: None,
        },
        extraction_strategies: ExtractionStrategies {
            structure_extraction_strategy: Some(StructureExtractionStrategyInfo::default()),
            encoding_detection_strategy: Some(EncodingDetectionStrategyInfo::default()),
        },
        encoding_detected: "utf-8".into(),
        attachment_info: AttachmentInfo::default(),
        parent_info: ParentInfo::default(),
        document_reader_info: reader_info,
    }
}

fn build_service<'a>(store: &'a InMemoryCorpusStore) -> DocumentReadingService<'a> {
    DocumentReadingService::new(store, Vec::new()).expect("service")
}

fn first_segment_text(document: &Document) -> &str {
    document
        .segments
        .first()
        .map(|segment| segment.text.trim())
        .unwrap_or_default()
}

fn document_contains_segment_text(document: &Document, needle: &str) -> bool {
    document
        .segments
        .iter()
        .any(|segment| segment.text.contains(needle))
}

#[test]
fn reads_plain_text_when_not_cached() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".txt").tempfile().expect("temp file");
    writeln!(file, "Rust makes systems fast.").unwrap();
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert_eq!(first_segment_text(&document), "Rust makes systems fast.");
    assert_eq!(document.encoding_detected, "utf-8");
    assert_eq!(document.metadata.file_type, "text");
    assert_eq!(
        document.document_reader_info.file_type_handler,
        "text/plain"
    );
}

#[test]
fn returns_cached_document_when_same_handler() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".txt").tempfile().expect("temp file");
    writeln!(file, "should not be read").unwrap();
    file.flush().unwrap();
    let hash = compute_hash_from_path(file.path());

    let cached_reader_info = DocumentReaderInfo {
        factory_id: "plain-text".into(),
        factory_version: 1,
        file_type_handler: "text/plain".into(),
    };
    let cached_document = make_document(
        "cached body",
        hash.clone(),
        cached_reader_info.clone(),
        file.path(),
    );
    store.insert(DocumentRecord {
        document: cached_document.clone(),
        reader_info: cached_reader_info,
    });

    let document = service.read(file.path()).expect("read document");
    assert_eq!(document, cached_document);
}

#[test]
fn reprocesses_when_handler_differs() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".txt").tempfile().expect("temp file");
    write!(file, "fresh content").unwrap();
    file.flush().unwrap();
    let hash = compute_hash_from_path(file.path());

    let cached_reader_info = DocumentReaderInfo {
        factory_id: "legacy".into(),
        factory_version: 1,
        file_type_handler: "legacy-handler".into(),
    };
    let cached_document = make_document(
        "legacy text",
        hash.clone(),
        cached_reader_info.clone(),
        "/tmp/legacy.txt",
    );
    store.insert(DocumentRecord {
        document: cached_document,
        reader_info: cached_reader_info,
    });

    let document = service.read(file.path()).expect("read document");
    assert_eq!(first_segment_text(&document), "fresh content");
    assert_eq!(
        document.document_reader_info.file_type_handler,
        "text/plain"
    );
}

#[test]
fn respects_fixed_factory_policy() {
    let store = InMemoryCorpusStore::with_policy(FactoryVersionPolicy::Fixed(1));
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".txt").tempfile().expect("temp file");
    writeln!(file, "Fixed policy").unwrap();
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert_eq!(document.document_reader_info.factory_version, 1);
}

#[test]
fn reads_csv_document() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".csv").tempfile().expect("temp file");
    writeln!(file, "name,age\nAlice,30").unwrap();
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert!(document_contains_segment_text(&document, "Alice,30"));
    assert_eq!(document.document_reader_info.factory_id, "csv");
    assert_eq!(document.metadata.file_type, "csv");
}

#[test]
fn reads_html_document() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new()
        .suffix(".html")
        .tempfile()
        .expect("temp file");
    writeln!(
        file,
        "<html><body><p>Hello <strong>World</strong></p></body></html>"
    )
    .unwrap();
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert!(first_segment_text(&document).contains("Hello"));
    assert_eq!(document.document_reader_info.factory_id, "html");
    assert_eq!(document.metadata.file_type, "html");
}

#[test]
fn reads_pdf_document_fallback() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new().suffix(".pdf").tempfile().expect("temp file");
    write!(file, "This is a fake pdf payload").unwrap();
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert!(first_segment_text(&document).contains("fake pdf"));
    assert_eq!(document.document_reader_info.factory_id, "pdf");
    assert_eq!(document.metadata.file_type, "pdf");
}

#[test]
fn reads_excel_document_zip() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new()
        .suffix(".xlsx")
        .tempfile()
        .expect("temp file");
    {
        let options = FileOptions::default().compression_method(CompressionMethod::Stored);
        let mut writer = ZipWriter::new(file.as_file_mut());
        writer
            .start_file("[Content_Types].xml", options)
            .expect("zip");
        writer.write_all(b"<Types></Types>").expect("write");
        writer.start_file("sheet1.xml", options).expect("sheet");
        writer
            .write_all(
                b"<worksheet><sheetData><row><c><v>Hello Excel</v></c></row></sheetData></worksheet>",
            )
            .expect("sheet data");
        writer.finish().expect("finish");
    }
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert!(first_segment_text(&document).contains("Hello Excel"));
    assert_eq!(document.document_reader_info.factory_id, "excel");
    assert_eq!(document.metadata.file_type, "excel");
}

#[test]
fn reads_docx_document_zip() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let mut file = Builder::new()
        .suffix(".docx")
        .tempfile()
        .expect("temp file");
    {
        let options = FileOptions::default().compression_method(CompressionMethod::Stored);
        let mut writer = ZipWriter::new(file.as_file_mut());
        writer
            .start_file("word/document.xml", options)
            .expect("doc xml");
        writer
            .write_all(b"<w:document><w:body><w:p>Hello Docx</w:p></w:body></w:document>")
            .expect("doc text");
        writer.finish().expect("finish docx");
    }
    file.flush().unwrap();

    let document = service.read(file.path()).expect("read document");
    assert!(first_segment_text(&document).contains("Hello Docx"));
    assert_eq!(document.document_reader_info.factory_id, "docx");
    assert_eq!(document.metadata.file_type, "word");
}

#[test]
fn docx_heading_structure_is_extracted() {
    let store = InMemoryCorpusStore::new();
    let service = build_service(&store);

    let path = Path::new("tests/fixtures/documents/word/headings_depth_2.docx");
    let document = service.read(path).expect("read docx fixture");

    let heading_paths: Vec<String> = document
        .structure
        .iter()
        .filter(|element| element.element_type == "heading")
        .map(|element| element.hierarchy_path.clone())
        .collect();
    assert!(heading_paths.contains(&"native-heading-style::1".into()));
    assert!(heading_paths.contains(&"native-heading-style::1.1".into()));

    let heading_level_one = document
        .structure
        .iter()
        .find(|element| {
            element.element_type == "heading" && element.hierarchy_path == "native-heading-style::1"
        })
        .expect("heading level 1");
    assert!(!heading_level_one.label.is_empty());

    let heading_level_two = document
        .structure
        .iter()
        .find(|element| {
            element.element_type == "heading"
                && element.hierarchy_path == "native-heading-style::1.1"
        })
        .expect("heading level 2");
    assert_eq!(
        heading_level_two.parent_id.as_deref(),
        Some("docx-heading-1")
    );

    assert!(
        document
            .segments
            .iter()
            .any(|segment| segment.struct_path == "native-heading-style::1")
    );
    assert!(
        document
            .segments
            .iter()
            .any(|segment| segment.struct_path == "native-heading-style::1.1")
    );
}
