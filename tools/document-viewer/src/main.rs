use eframe::egui::{
    self, CentralPanel, ScrollArea, TextEdit, scroll_area::ScrollBarVisibility, vec2,
};
use eframe::{App, CreationContext, Frame, NativeOptions, Theme};
use extractous::{Extractor, OfficeParserConfig};
use hybred_search_rs_2::document::{Document, PageSegmentInfo};
use hybred_search_rs_2::document_reading_service::{
    CorpusStore, DocumentReadingService, DocumentRecord, FactoryVersionPolicy, ServiceError,
    StoreMetadata,
};
use hybred_search_rs_2::extractous_fallback::docx_xml_fallback;
use rfd::FileDialog;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Mutex;

fn main() -> eframe::Result<()> {
    let mut options = NativeOptions::default();
    options.default_theme = Theme::Dark;
    eframe::run_native(
        "Document Viewer",
        options,
        Box::new(|cc| Box::new(DocumentViewerApp::new(cc))),
    )
}

struct DocumentViewerApp {
    file_path: String,
    status: String,
    document_text: String,
    extractous_status: String,
    extractous_xml: String,
    extractous_metadata: Vec<(String, Vec<String>)>,
}

impl DocumentViewerApp {
    fn new(cc: &CreationContext<'_>) -> Self {
        install_japanese_fonts(&cc.egui_ctx);
        Self {
            file_path: String::new(),
            status: "Select a file to inspect.".into(),
            document_text: String::new(),
            extractous_status: String::new(),
            extractous_xml: String::new(),
            extractous_metadata: Vec::new(),
        }
    }

    fn open_file_picker(&mut self) {
        if let Some(path) = FileDialog::new().pick_file() {
            self.file_path = path.display().to_string();
        }
    }

    fn load_document(&mut self) {
        if self.file_path.trim().is_empty() {
            self.status = "Specify a file path first.".into();
            self.document_text.clear();
            self.extractous_status.clear();
            self.extractous_xml.clear();
            self.extractous_metadata.clear();
            return;
        }

        let path = Path::new(&self.file_path);

        match read_document(path) {
            Ok(doc) => {
                self.status = "Document loaded.".into();
                self.document_text = format_document(&doc);
            }
            Err(err) => {
                self.status = format!("Failed: {err}");
                self.document_text.clear();
            }
        }

        match extract_with_extractous(path) {
            Ok(result) => {
                self.extractous_status = format!(
                    "Extractous succeeded ({} characters, {} metadata entries).",
                    result.xml.chars().count(),
                    result.metadata.len()
                );
                self.extractous_xml = result.xml;
                self.extractous_metadata = result.metadata;
            }
            Err(err) => {
                self.extractous_status = err;
                self.extractous_xml.clear();
                self.extractous_metadata.clear();
            }
        }
    }
}

impl App for DocumentViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        CentralPanel::default().show(ctx, |ui| {
            ui.heading("Document Viewer");
            ui.horizontal(|ui| {
                ui.label("File path:");
                ui.add(TextEdit::singleline(&mut self.file_path).desired_width(400.0));
                if ui.button("Browse").clicked() {
                    self.open_file_picker();
                }
            });
            if ui.button("Load document").clicked() {
                self.load_document();
            }
            ui.separator();
            ui.label(format!("Status: {}", self.status));
            ui.separator();
            ScrollArea::both()
                .id_source("document_output")
                .auto_shrink([false; 2])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                .max_height(320.0)
                .show(ui, |scroll_ui| {
                    scroll_ui.add_sized(
                        vec2(scroll_ui.available_width().max(480.0), 320.0),
                        TextEdit::multiline(&mut self.document_text)
                            .code_editor()
                            .desired_width(f32::INFINITY)
                            .interactive(false),
                    );
                });
            ui.separator();
            ui.heading("Extractous XML");
            ui.label(&self.extractous_status);
            if !self.extractous_xml.is_empty() {
                ScrollArea::vertical()
                    .id_source("extractous_xml")
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                    .max_height(320.0)
                    .show(ui, |scroll_ui| {
                        scroll_ui.add(
                            TextEdit::multiline(&mut self.extractous_xml)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
            }
            if !self.extractous_metadata.is_empty() {
                ui.collapsing("Extractous metadata", |meta_ui| {
                    for (key, values) in &self.extractous_metadata {
                        if values.is_empty() {
                            meta_ui.label(format!("{key}: <empty>"));
                        } else if values.len() == 1 {
                            meta_ui.label(format!("{key}: {}", values[0]));
                        } else {
                            meta_ui.label(format!("{key}:"));
                            for value in values {
                                meta_ui.label(format!("  - {value}"));
                            }
                        }
                    }
                });
            }
        });
    }
}

fn read_document(path: &Path) -> Result<Document, ServiceError> {
    let store = EmptyCorpusStore::new();
    let service = DocumentReadingService::new(&store, Vec::new())?;
    service.read(path)
}

struct ExtractousResult {
    xml: String,
    metadata: Vec<(String, Vec<String>)>,
}

fn extract_with_extractous(path: &Path) -> Result<ExtractousResult, String> {
    let mut extractor = Extractor::new()
        .set_xml_output(true)
        .set_office_config(OfficeParserConfig::new())
        .set_extract_string_max_length(4_000_000);

    let path_str = path.to_string_lossy();
    match extractor.extract_file_to_string(path_str.as_ref()) {
        Ok((xml, metadata)) => Ok(ExtractousResult {
            xml,
            metadata: metadata_to_vec(metadata),
        }),
        Err(err) => {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if extension == "docx" {
                match docx_xml_fallback(path, &err.to_string()) {
                    Ok((xml, metadata)) => Ok(ExtractousResult {
                        xml,
                        metadata: metadata_to_vec(metadata),
                    }),
                    Err(fallback_err) => Err(format!("extractous fallback failed: {fallback_err}")),
                }
            } else {
                Err(format!("extractous failed: {err}"))
            }
        }
    }
}

fn metadata_to_vec(
    metadata: std::collections::HashMap<String, Vec<String>>,
) -> Vec<(String, Vec<String>)> {
    let mut entries: Vec<(String, Vec<String>)> = metadata.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

struct EmptyCorpusStore {
    documents: Mutex<HashMap<String, DocumentRecord>>,
}

impl EmptyCorpusStore {
    fn new() -> Self {
        Self {
            documents: Mutex::new(HashMap::new()),
        }
    }
}

impl CorpusStore for EmptyCorpusStore {
    fn find_by_content_hash(&self, hash: &str) -> Result<Option<DocumentRecord>, ServiceError> {
        let guard = self.documents.lock().unwrap();
        Ok(guard.get(hash).cloned())
    }

    fn get_metadata(&self) -> Result<StoreMetadata, ServiceError> {
        Ok(StoreMetadata {
            current_factory_version: 1,
            factory_version_policy: FactoryVersionPolicy::Latest,
        })
    }
}

fn install_japanese_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "jp_fallback".into(),
        FontData::from_static(include_bytes!("../../fonts/BIZUDPGothic-Regular.ttf")),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "jp_fallback".into());
    }
    ctx.set_fonts(fonts);
}

fn format_document(doc: &Document) -> String {
    let mut output = String::new();
    writeln!(&mut output, "Segments ({}):", doc.segments.len()).unwrap();
    if doc.segments.is_empty() {
        writeln!(&mut output, "  <empty>").unwrap();
    } else {
        for (idx, segment) in doc.segments.iter().enumerate() {
            writeln!(&mut output, "  [{}]", idx).unwrap();
            writeln!(&mut output, "    text: {}", segment.text).unwrap();
            writeln!(&mut output, "    struct_path: {}", segment.struct_path).unwrap();
            writeln!(&mut output, "    struct_info:").unwrap();
            writeln!(
                &mut output,
                "      type: {}",
                segment.struct_info.element_type
            )
            .unwrap();
            writeln!(&mut output, "      label: {}", segment.struct_info.label).unwrap();
            writeln!(&mut output, "      id: {}", segment.struct_info.id).unwrap();
            writeln!(
                &mut output,
                "    page_info: {}",
                format_page_info(&segment.page_info)
            )
            .unwrap();
        }
    }

    writeln!(
        &mut output,
        "\nStructure elements ({}):",
        doc.structure.len()
    )
    .unwrap();
    if doc.structure.is_empty() {
        writeln!(&mut output, "  <empty>").unwrap();
    } else {
        for (idx, element) in doc.structure.iter().enumerate() {
            writeln!(&mut output, "  [{}]", idx).unwrap();
            writeln!(&mut output, "    id: {}", element.id).unwrap();
            writeln!(&mut output, "    type: {}", element.element_type).unwrap();
            writeln!(&mut output, "    label: {}", element.label).unwrap();
            writeln!(
                &mut output,
                "    hierarchy_path: {}",
                element.hierarchy_path
            )
            .unwrap();
            writeln!(
                &mut output,
                "    parent_id: {}",
                element.parent_id.as_deref().unwrap_or("None")
            )
            .unwrap();
            writeln!(
                &mut output,
                "    extraction_strategy: {}",
                element.metadata.extraction_strategy
            )
            .unwrap();
            if element.metadata.raw_text_patterns.is_empty() {
                writeln!(&mut output, "    raw_text_patterns: []").unwrap();
            } else {
                writeln!(
                    &mut output,
                    "    raw_text_patterns: [{}]",
                    element.metadata.raw_text_patterns.join(", ")
                )
                .unwrap();
            }
        }
    }

    writeln!(&mut output, "\nMetadata:").unwrap();
    writeln!(&mut output, "  file_name: {}", doc.metadata.file_name).unwrap();
    writeln!(&mut output, "  file_path: {}", doc.metadata.file_path).unwrap();
    writeln!(&mut output, "  file_type: {}", doc.metadata.file_type).unwrap();
    writeln!(&mut output, "  content_hash: {}", doc.metadata.content_hash).unwrap();
    writeln!(&mut output, "  file_size: {} bytes", doc.metadata.file_size).unwrap();
    writeln!(&mut output, "  created_at: {}", doc.metadata.created_at).unwrap();
    writeln!(
        &mut output,
        "  modified_at: {}",
        display_option(&doc.metadata.modified_at)
    )
    .unwrap();
    writeln!(
        &mut output,
        "  title_detected: {}",
        display_option(&doc.metadata.title_detected)
    )
    .unwrap();
    writeln!(
        &mut output,
        "  subject_detected: {}",
        display_option(&doc.metadata.subject_detected)
    )
    .unwrap();
    writeln!(
        &mut output,
        "  language_detected: {}",
        display_option(&doc.metadata.language_detected)
    )
    .unwrap();
    writeln!(
        &mut output,
        "  charset_declared: {}",
        display_option(&doc.metadata.charset_declared)
    )
    .unwrap();

    writeln!(&mut output, "\nAttachment info:").unwrap();
    writeln!(
        &mut output,
        "  has_attachments: {}",
        doc.attachment_info.has_attachments
    )
    .unwrap();
    writeln!(
        &mut output,
        "  attachment_count: {}",
        doc.attachment_info.attachment_count
    )
    .unwrap();
    writeln!(
        &mut output,
        "  attached_doc_ids: [{}]",
        doc.attachment_info.attached_doc_ids.join(", ")
    )
    .unwrap();

    writeln!(&mut output, "\nParent info:").unwrap();
    writeln!(
        &mut output,
        "  attached_to_doc_id: {}",
        display_option(&doc.parent_info.attached_to_doc_id)
    )
    .unwrap();
    writeln!(
        &mut output,
        "  original_attachment_name: {}",
        display_option(&doc.parent_info.original_attachment_name)
    )
    .unwrap();

    writeln!(&mut output, "\nReader info:").unwrap();
    writeln!(
        &mut output,
        "  factory_id: {}",
        doc.document_reader_info.factory_id
    )
    .unwrap();
    writeln!(
        &mut output,
        "  factory_version: {}",
        doc.document_reader_info.factory_version
    )
    .unwrap();
    writeln!(
        &mut output,
        "  file_type_handler: {}",
        doc.document_reader_info.file_type_handler
    )
    .unwrap();

    writeln!(&mut output, "\nExtraction strategies:").unwrap();
    if let Some(strategy) = &doc.extraction_strategies.structure_extraction_strategy {
        writeln!(&mut output, "  structure_extraction_strategy:").unwrap();
        writeln!(&mut output, "    source: {}", strategy.source).unwrap();
        writeln!(&mut output, "    methods: {}", strategy.methods.join(", ")).unwrap();
        writeln!(&mut output, "    version: {}", strategy.version).unwrap();
        writeln!(
            &mut output,
            "    consensus: {}",
            format_consensus(&strategy.consensus_info)
        )
        .unwrap();
    } else {
        writeln!(&mut output, "  structure_extraction_strategy: None").unwrap();
    }

    if let Some(strategy) = &doc.extraction_strategies.encoding_detection_strategy {
        writeln!(&mut output, "  encoding_detection_strategy:").unwrap();
        writeln!(&mut output, "    source: {}", strategy.source).unwrap();
        writeln!(&mut output, "    methods: {}", strategy.methods.join(", ")).unwrap();
        writeln!(&mut output, "    version: {}", strategy.version).unwrap();
        writeln!(
            &mut output,
            "    consensus: {}",
            format_consensus(&strategy.consensus_info)
        )
        .unwrap();
    } else {
        writeln!(&mut output, "  encoding_detection_strategy: None").unwrap();
    }
    writeln!(
        &mut output,
        "\nEncoding detected: {}",
        doc.encoding_detected
    )
    .unwrap();

    output
}

fn format_page_info(page: &Option<PageSegmentInfo>) -> String {
    match page {
        Some(info) => format!(
            "{{ start_page: {}, end_page: {} }}",
            info.start_page, info.end_page
        ),
        None => "None".into(),
    }
}
fn display_option<T: ToString>(value: &Option<T>) -> String {
    value
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| "None".into())
}

fn format_consensus(consensus: &Option<hybred_search_rs_2::document::ConsensusInfo>) -> String {
    match consensus {
        Some(info) => {
            let mut sections = vec![
                format!("agreement: {}", info.agreement),
                format!("selected_result: {}", info.selected_result),
                format!("selection_criteria: {}", info.selection_criteria),
            ];
            if info.methods_results.is_empty() {
                sections.push("methods_results: []".into());
            } else {
                let joined = info
                    .methods_results
                    .iter()
                    .map(|(method, result)| format!("({method}, {result})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                sections.push(format!("methods_results: [{joined}]"));
            }
            format!("{{ {} }}", sections.join(", "))
        }
        None => "None".into(),
    }
}
