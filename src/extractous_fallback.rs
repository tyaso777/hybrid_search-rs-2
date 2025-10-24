use crate::document::Document;
use crate::document_reader::{DocumentReader, DocxDocumentReader};
use extractous::Metadata;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

pub fn docx_text_fallback(path: &Path, cause: &str) -> Result<(String, Metadata), String> {
    let document = read_docx_document(path)?;
    let text = assemble_text(&document);
    let mut metadata = fallback_metadata(&document, cause);
    metadata.insert("fallback:mode".into(), vec!["text".into()]);
    Ok((text, metadata))
}

pub fn docx_xml_fallback(path: &Path, cause: &str) -> Result<(String, Metadata), String> {
    let document = read_docx_document(path)?;
    let xml = read_word_document_xml(path)?;
    let mut metadata = fallback_metadata(&document, cause);
    metadata.insert("fallback:mode".into(), vec!["word/document.xml".into()]);
    Ok((xml, metadata))
}

fn read_docx_document(path: &Path) -> Result<Document, String> {
    let mut reader = DocxDocumentReader::new(PathBuf::from(path));
    reader.read().map_err(|err| err.to_string())
}

fn assemble_text(document: &Document) -> String {
    if document.segments.is_empty() {
        return String::new();
    }

    let mut combined = String::new();
    for (idx, segment) in document.segments.iter().enumerate() {
        if idx > 0 {
            combined.push('\n');
        }
        combined.push_str(segment.text.trim_end());
    }
    combined
}

fn fallback_metadata(document: &Document, cause: &str) -> Metadata {
    let mut metadata: Metadata = HashMap::new();
    metadata.insert("fallback:source".into(), vec!["native_docx_reader".into()]);
    metadata.insert("fallback:original_error".into(), vec![cause.to_string()]);
    metadata.insert(
        "fallback:file_name".into(),
        vec![document.metadata.file_name.clone()],
    );
    metadata.insert(
        "fallback:file_path".into(),
        vec![document.metadata.file_path.clone()],
    );
    metadata.insert(
        "fallback:file_type".into(),
        vec![document.metadata.file_type.clone()],
    );
    metadata.insert(
        "fallback:file_size".into(),
        vec![document.metadata.file_size.to_string()],
    );
    metadata.insert(
        "fallback:encoding_detected".into(),
        vec![document.encoding_detected.clone()],
    );
    metadata.insert(
        "fallback:segment_count".into(),
        vec![document.segments.len().to_string()],
    );
    metadata.insert(
        "fallback:content_hash".into(),
        vec![document.metadata.content_hash.clone()],
    );
    metadata.insert(
        "fallback:document_reader_factory".into(),
        vec![document.document_reader_info.factory_id.clone()],
    );
    metadata.insert(
        "fallback:document_reader_version".into(),
        vec![document.document_reader_info.factory_version.to_string()],
    );

    metadata.insert(
        "fallback:attachment_count".into(),
        vec![document.attachment_info.attachment_count.to_string()],
    );
    metadata.insert(
        "fallback:has_attachments".into(),
        vec![document.attachment_info.has_attachments.to_string()],
    );
    if !document.attachment_info.attached_doc_ids.is_empty() {
        metadata.insert(
            "fallback:attached_doc_ids".into(),
            document.attachment_info.attached_doc_ids.clone(),
        );
    }

    metadata.insert(
        "fallback:created_at".into(),
        vec![document.metadata.created_at.to_rfc3339()],
    );
    if let Some(modified_at) = document.metadata.modified_at {
        metadata.insert(
            "fallback:modified_at".into(),
            vec![modified_at.to_rfc3339()],
        );
    }
    if let Some(title) = document.metadata.title_detected.as_ref() {
        metadata.insert("fallback:title_detected".into(), vec![title.clone()]);
    }
    if let Some(subject) = document.metadata.subject_detected.as_ref() {
        metadata.insert("fallback:subject_detected".into(), vec![subject.clone()]);
    }
    if let Some(language) = document.metadata.language_detected.as_ref() {
        metadata.insert("fallback:language_detected".into(), vec![language.clone()]);
    }
    if let Some(charset) = document.metadata.charset_declared.as_ref() {
        metadata.insert("fallback:charset_declared".into(), vec![charset.clone()]);
    }
    metadata
}

fn read_word_document_xml(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|err| err.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|err| err.to_string())?;
    let mut xml_file = archive
        .by_name("word/document.xml")
        .map_err(|err| err.to_string())?;
    let mut contents = String::new();
    xml_file
        .read_to_string(&mut contents)
        .map_err(|err| err.to_string())?;
    Ok(contents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn docx_text_fallback_extracts_text() {
        let path = excel_docx_fixture();
        let (text, metadata) = docx_text_fallback(&path, "test error").expect("fallback text");

        assert!(!text.trim().is_empty(), "fallback should produce text");
        assert_eq!(
            metadata
                .get("fallback:mode")
                .and_then(|values| values.first())
                .map(String::as_str),
            Some("text")
        );
        assert_eq!(
            metadata
                .get("fallback:original_error")
                .and_then(|values| values.first())
                .map(String::as_str),
            Some("test error")
        );
    }

    #[test]
    fn docx_xml_fallback_extracts_document_xml() {
        let path = excel_docx_fixture();
        let (xml, metadata) = docx_xml_fallback(&path, "test error").expect("fallback xml");

        assert!(
            xml.contains("<w:document"),
            "fallback xml should contain WordprocessingML"
        );
        assert_eq!(
            metadata
                .get("fallback:mode")
                .and_then(|values| values.first())
                .map(String::as_str),
            Some("word/document.xml")
        );
    }

    fn excel_docx_fixture() -> PathBuf {
        let dir = Path::new("tests/fixtures/documents/word");
        let entries = fs::read_dir(dir).expect("fixtures directory");
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("docx"))
                .unwrap_or(false)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.contains("Excel"))
                    .unwrap_or(false)
            {
                return path;
            }
        }
        panic!("Excel docx fixture not found");
    }
}
