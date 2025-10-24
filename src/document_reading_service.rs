use std::path::Path;

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::document::{Document, DocumentReaderInfo};
use crate::document_reader_factory::{
    CsvDocumentReaderFactory, DocumentReaderFactory, DocxDocumentReaderFactory,
    ExcelDocumentReaderFactory, FactoryError, HtmlDocumentReaderFactory,
    MarkdownDocumentReaderFactory, PdfDocumentReaderFactory, PlainTextDocumentReaderFactory,
};

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("factory error: {0}")]
    Factory(#[from] FactoryError),
    #[error("reader error: {0}")]
    Reader(#[from] crate::document_reader::ReaderError),
    #[error("no reader found for file: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone)]
pub struct StoreMetadata {
    pub current_factory_version: u32,
    pub factory_version_policy: FactoryVersionPolicy,
}

#[derive(Debug, Clone)]
pub enum FactoryVersionPolicy {
    Latest,
    Fixed(u32),
}

pub trait CorpusStore: Send + Sync {
    fn find_by_content_hash(&self, hash: &str) -> Result<Option<DocumentRecord>, ServiceError>;
    fn get_metadata(&self) -> Result<StoreMetadata, ServiceError>;
}

#[derive(Debug, Clone)]
pub struct DocumentRecord {
    pub document: Document,
    pub reader_info: crate::document::DocumentReaderInfo,
}

pub struct DocumentReadingService<'a> {
    corpus_store: &'a dyn CorpusStore,
    factories: Vec<Box<dyn DocumentReaderFactory>>,
}

impl<'a> DocumentReadingService<'a> {
    pub fn new(
        corpus_store: &'a dyn CorpusStore,
        factories: Vec<Box<dyn DocumentReaderFactory>>,
    ) -> Result<Self, ServiceError> {
        let factories = if factories.is_empty() {
            vec![
                Box::new(ExcelDocumentReaderFactory) as Box<dyn DocumentReaderFactory>,
                Box::new(DocxDocumentReaderFactory),
                Box::new(PdfDocumentReaderFactory),
                Box::new(HtmlDocumentReaderFactory),
                Box::new(MarkdownDocumentReaderFactory),
                Box::new(CsvDocumentReaderFactory),
                Box::new(PlainTextDocumentReaderFactory),
            ]
        } else {
            factories
        };
        let _ = corpus_store.get_metadata()?;
        Ok(Self {
            corpus_store,
            factories,
        })
    }

    pub fn read<P: AsRef<Path>>(&self, file_path: P) -> Result<Document, ServiceError> {
        let path = file_path.as_ref();
        let bytes = std::fs::read(path)?;
        let hash = compute_hash(&bytes);

        let store_metadata = self.corpus_store.get_metadata()?;
        let factory_index = self
            .select_factory_index(path, &store_metadata)
            .ok_or_else(|| ServiceError::Unsupported(path.display().to_string()))?;

        let target_info = self.preview_reader_info(path, factory_index)?;

        if let Some(existing) = self.corpus_store.find_by_content_hash(&hash)? {
            if existing.reader_info.file_type_handler == target_info.file_type_handler {
                return Ok(existing.document);
            }
        }

        let mut reader = self.factories[factory_index].create(path)?;
        let mut document = reader.read()?;
        document.metadata.content_hash = hash;
        Ok(document)
    }

    fn preview_reader_info(
        &self,
        path: &Path,
        index: usize,
    ) -> Result<DocumentReaderInfo, ServiceError> {
        let reader = self.factories[index].create(path)?;
        Ok(reader.info().clone())
    }

    fn select_factory_index(&self, path: &Path, metadata: &StoreMetadata) -> Option<usize> {
        let mut candidates: Vec<(usize, u32)> = self
            .factories
            .iter()
            .enumerate()
            .filter_map(|(idx, factory)| {
                if factory.supports(path) {
                    Some((idx, factory.version()))
                } else {
                    None
                }
            })
            .collect();

        if candidates.is_empty() {
            return None;
        }

        candidates.sort_by_key(|(_, version)| *version);

        match metadata.factory_version_policy {
            FactoryVersionPolicy::Latest => {
                let limit = metadata.current_factory_version;
                candidates
                    .iter()
                    .rev()
                    .find(|(_, version)| *version <= limit)
                    .map(|(idx, _)| *idx)
                    .or_else(|| candidates.last().map(|(idx, _)| *idx))
            }
            FactoryVersionPolicy::Fixed(target) => candidates
                .iter()
                .find(|(_, version)| *version == target)
                .map(|(idx, _)| *idx)
                .or_else(|| {
                    candidates
                        .iter()
                        .rev()
                        .find(|(_, version)| *version <= target)
                        .map(|(idx, _)| *idx)
                })
                .or_else(|| candidates.last().map(|(idx, _)| *idx)),
        }
    }
}

fn compute_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}
