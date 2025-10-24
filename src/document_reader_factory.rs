use std::path::Path;

use thiserror::Error;

use crate::document_reader::{
    CsvDocumentReader, DocumentReader, DocxDocumentReader, ExcelDocumentReader, HtmlDocumentReader,
    MarkdownDocumentReader, PdfDocumentReader, PlainTextDocumentReader, ReaderError,
};

#[derive(Debug, Error)]
pub enum FactoryError {
    #[error("unsupported file type: {0}")]
    Unsupported(String),
    #[error("reader error: {0}")]
    Reader(#[from] ReaderError),
}

pub trait DocumentReaderFactory: Send + Sync {
    fn id(&self) -> &str;
    fn version(&self) -> u32;
    fn file_type_handler(&self) -> &str;
    fn supports(&self, path: &Path) -> bool;
    fn create(&self, path: &Path) -> Result<Box<dyn DocumentReader>, FactoryError>;
}

macro_rules! simple_factory {
    ($name:ident, $reader:ident, $id:expr, $version:expr, $handler:expr, [$($ext:expr),+ $(,)?]) => {
        #[derive(Debug, Default)]
        pub struct $name;

        impl DocumentReaderFactory for $name {
            fn id(&self) -> &str {
                $id
            }

            fn version(&self) -> u32 {
                $version
            }

            fn file_type_handler(&self) -> &str {
                $handler
            }

            fn supports(&self, path: &Path) -> bool {
                match path.extension().and_then(|e| e.to_str()).map(|s| s.to_lowercase()) {
                    Some(ext) => matches!(ext.as_str(), $($ext)|+),
                    None => false,
                }
            }

            fn create(&self, path: &Path) -> Result<Box<dyn DocumentReader>, FactoryError> {
                if !self.supports(path) {
                    return Err(FactoryError::Unsupported(path.display().to_string()));
                }
                Ok(Box::new($reader::new(path.to_path_buf())))
            }
        }
    };
}

simple_factory!(
    PlainTextDocumentReaderFactory,
    PlainTextDocumentReader,
    "plain-text",
    1,
    "text/plain",
    ["txt", "text"]
);

simple_factory!(
    CsvDocumentReaderFactory,
    CsvDocumentReader,
    "csv",
    1,
    "text/csv",
    ["csv"]
);

simple_factory!(
    MarkdownDocumentReaderFactory,
    MarkdownDocumentReader,
    "markdown",
    1,
    "text/markdown",
    ["md", "markdown"]
);

simple_factory!(
    HtmlDocumentReaderFactory,
    HtmlDocumentReader,
    "html",
    1,
    "text/html",
    ["html", "htm"]
);

simple_factory!(
    PdfDocumentReaderFactory,
    PdfDocumentReader,
    "pdf",
    1,
    "application/pdf",
    ["pdf"]
);

simple_factory!(
    ExcelDocumentReaderFactory,
    ExcelDocumentReader,
    "excel",
    1,
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ["xlsx", "xlsm", "xlsb", "xls"]
);

simple_factory!(
    DocxDocumentReaderFactory,
    DocxDocumentReader,
    "docx",
    1,
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ["docx", "docm"]
);
