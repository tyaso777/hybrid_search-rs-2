use eframe::egui::{
    self, FontData, FontDefinitions, FontFamily, ScrollArea, TextEdit, Window,
    scroll_area::ScrollBarVisibility,
};
use eframe::{App, CreationContext, Frame, NativeOptions};
use extractous::{Extractor, OfficeParserConfig};
use hybred_search_rs_2::extractous_fallback::docx_xml_fallback;
use once_cell::sync::Lazy;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use regex::{Captures, Regex};
use rfd::FileDialog;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

static NUMERIC_ENTITY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#(x?)([0-9a-fA-F]+);").unwrap());
const SENTENCE_TERMINATORS: &[char] = &[
    '\u{3002}', '\u{ff0e}', '.', '!', '?', '\u{ff01}', '\u{ff1f}',
];
const SENTENCE_CLOSERS: &[char] = &[
    '"', '\'', '\u{201d}', '\u{2019}', '\u{300d}', '\u{300f}', '\u{300b}', '\u{3009}', '\u{3011}',
    '\u{3015}', '\u{ff09}', '\u{ff3d}',
];
const REPLACEMENT_CHAR: char = '\u{FFFD}';
const MIN_ALLOWED_NORMAL_MIN: usize = 50;
const DEFAULT_MIN_HEADING_CHUNK_SIZE: usize = 100;
const DEFAULT_MIN_NORMAL_CHUNK_SIZE: usize = 450;
const DEFAULT_MAX_NORMAL_CHUNK_SIZE: usize = 600;
const DEFAULT_MAX_STRUCTURAL_CHUNK_SIZE: usize = 2000;

fn main() -> eframe::Result<()> {
    let options = NativeOptions::default();
    eframe::run_native(
        "XML Chunker Lab",
        options,
        Box::new(|cc| Box::new(XmlChunkerApp::new(cc))),
    )
}

#[derive(Clone, Default)]
struct SectionContext {
    heading1: Option<Rc<String>>,
    heading2: Option<Rc<String>>,
    in_attachment: bool,
}

#[derive(Clone)]
struct SentenceUnit {
    text: String,
    tag: Option<String>,
    context: SectionContext,
}

#[derive(Clone, Default)]
struct ChunkMetadata {
    heading1: Option<Rc<String>>,
    heading2: Option<Rc<String>>,
    has_attachment: bool,
}

#[derive(Clone)]
struct ChunkedSection {
    text: String,
    meta: ChunkMetadata,
}

#[derive(Debug, Clone)]
struct SentenceDiagnostics {
    block_count: usize,
    total_secs: f32,
    append_secs: f32,
    scan_secs: f32,
    drain_secs: f32,
}

struct XmlChunkerApp {
    source_path: String,
    status: String,
    max_normal_size: usize,
    min_normal_size: usize,
    max_structural_size: usize,
    min_heading_size: usize,
    last_duration: Option<f32>,
    sentence_count: usize,
    chunk_summary: Option<ChunkSummary>,
    chunks: Vec<ChunkedSection>,
    extraction_duration: Option<f32>,
    sentence_duration: Option<f32>,
    chunk_duration: Option<f32>,
    sentence_diagnostics: Option<SentenceDiagnostics>,

    xml_preview: String,
    metadata_vec: Vec<(String, Vec<String>)>,
    metadata_map: HashMap<String, Vec<String>>,
    blocks: Vec<Block>,
    show_blocks_window: bool,
}

impl XmlChunkerApp {
    fn new(cc: &CreationContext<'_>) -> Self {
        install_japanese_fonts(&cc.egui_ctx);
        let mut app = Self {
            source_path: String::new(),
            status: "Select a document (PDF, Word, etc.) to begin.".into(),
            max_normal_size: DEFAULT_MAX_NORMAL_CHUNK_SIZE,
            min_normal_size: DEFAULT_MIN_NORMAL_CHUNK_SIZE,
            max_structural_size: DEFAULT_MAX_STRUCTURAL_CHUNK_SIZE,
            min_heading_size: DEFAULT_MIN_HEADING_CHUNK_SIZE,
            last_duration: None,
            sentence_count: 0,
            chunk_summary: None,
            chunks: Vec::new(),
            extraction_duration: None,
            sentence_duration: None,
            chunk_duration: None,
            sentence_diagnostics: None,
            xml_preview: String::new(),
            metadata_vec: Vec::new(),
            metadata_map: HashMap::new(),
            blocks: Vec::new(),
            show_blocks_window: false,
        };
        app.normalize_bounds();
        app
    }

    fn normalize_bounds(&mut self) {
        if self.min_normal_size < MIN_ALLOWED_NORMAL_MIN {
            self.min_normal_size = MIN_ALLOWED_NORMAL_MIN;
        }
        if self.min_heading_size < MIN_ALLOWED_NORMAL_MIN {
            self.min_heading_size = MIN_ALLOWED_NORMAL_MIN;
        }
        if self.min_heading_size > self.min_normal_size {
            self.min_heading_size = self.min_normal_size;
        }
        if self.min_normal_size > self.max_normal_size {
            self.max_normal_size = self.min_normal_size;
        }
        if self.max_structural_size < self.max_normal_size {
            self.max_structural_size = self.max_normal_size;
        }
    }

    fn open_file_picker(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter(
                "Supported",
                &["xml", "pdf", "docx", "doc", "pptx", "ppt", "rtf", "html"],
            )
            .pick_file()
        {
            self.source_path = path.display().to_string();
            if self.load_source() {
                self.run_chunking();
            }
        }
    }
    fn load_source(&mut self) -> bool {
        let trimmed = self.source_path.trim();
        if trimmed.is_empty() {
            self.status = "Input path is empty.".into();
            self.chunks.clear();
            self.chunk_summary = None;
            self.sentence_count = 0;
            self.blocks.clear();
            self.metadata_vec.clear();
            self.metadata_map.clear();
            self.xml_preview.clear();
            self.extraction_duration = None;
            self.sentence_duration = None;
            self.chunk_duration = None;
            self.sentence_diagnostics = None;
            return false;
        }

        let path = Path::new(trimmed);
        let start_extract = Instant::now();
        match extract_document(path) {
            Ok(data) => {
                self.extraction_duration = Some(start_extract.elapsed().as_secs_f32());
                let ExtractedData {
                    xml,
                    metadata_vec,
                    metadata_map,
                    blocks,
                } = data;
                self.xml_preview = xml;
                self.metadata_vec = metadata_vec;
                self.metadata_map = metadata_map;
                self.blocks = blocks;
                let total_chars: usize = self.blocks.iter().map(|b| b.text.chars().count()).sum();
                self.status = format!(
                    "Extracted {} blocks ({} characters total) from `{}`.",
                    self.blocks.len(),
                    total_chars,
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(trimmed)
                );
                self.chunks.clear();
                self.chunk_summary = None;
                self.sentence_count = 0;
                self.last_duration = None;
                self.sentence_duration = None;
                self.chunk_duration = None;
                self.sentence_diagnostics = None;
                true
            }
            Err(err) => {
                self.status = err;
                self.chunks.clear();
                self.chunk_summary = None;
                self.sentence_count = 0;
                self.blocks.clear();
                self.metadata_vec.clear();
                self.metadata_map.clear();
                self.xml_preview.clear();
                self.last_duration = None;
                self.extraction_duration = None;
                self.sentence_duration = None;
                self.chunk_duration = None;
                self.sentence_diagnostics = None;
                false
            }
        }
    }

    fn run_chunking(&mut self) {
        self.normalize_bounds();
        if self.blocks.is_empty() {
            self.status = "Load a document before chunking.".into();
            return;
        }

        let start_total = Instant::now();
        let start_sentence = Instant::now();
        let (sentence_units, diagnostics) =
            sentences_from_blocks(&self.blocks, self.max_normal_size);
        let sentence_elapsed = start_sentence.elapsed();
        self.sentence_count = sentence_units.len();
        self.sentence_diagnostics = Some(diagnostics.clone());
        println!(
            "Sentence diagnostics: blocks={}, append={:.3}s, scan={:.3}s, drain={:.3}s, total={:.3}s",
            diagnostics.block_count,
            diagnostics.append_secs,
            diagnostics.scan_secs,
            diagnostics.drain_secs,
            diagnostics.total_secs
        );

        if self.sentence_count == 0 {
            self.chunks.clear();
            self.chunk_summary = None;
            self.last_duration = Some(start_total.elapsed().as_secs_f32());
            self.sentence_duration = Some(sentence_elapsed.as_secs_f32());
            self.chunk_duration = None;
            self.status = "No sentences detected after preprocessing.".into();
            return;
        }

        let start_chunk = Instant::now();
        let bounds = ChunkBounds {
            min_heading: self.min_heading_size,
            min_normal: self.min_normal_size,
            max_normal: self.max_normal_size,
            max_structural: self.max_structural_size,
        };
        let chunks = aggregate_sentences(sentence_units, &bounds);
        let chunk_elapsed = start_chunk.elapsed();
        let summary = ChunkSummary::from_sections(&chunks);
        let total_elapsed = start_total.elapsed();
        self.last_duration = Some(total_elapsed.as_secs_f32());
        self.status = format!(
            "Chunked into {} sections from {} sentences in {:.3}s.",
            chunks.len(),
            self.sentence_count,
            self.last_duration.unwrap()
        );
        self.sentence_duration = Some(sentence_elapsed.as_secs_f32());
        self.chunk_duration = Some(chunk_elapsed.as_secs_f32());
        self.chunk_summary = Some(summary);
        self.chunks = chunks;
    }
}

impl App for XmlChunkerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("XML Chunker Lab");
            ui.horizontal(|ui| {
                ui.label("Source file:");
                ui.add(TextEdit::singleline(&mut self.source_path).desired_width(420.0));
                if ui.button("Browse...").clicked() {
                    self.open_file_picker();
                }
            });

            ui.horizontal(|ui| {
                if ui.button("Load document").clicked() {
                    if self.load_source() {
                        self.run_chunking();
                    }
                }
                if ui.button("Show blocks").clicked() {
                    if self.blocks.is_empty() {
                        self.status = "Load a document to inspect blocks.".into();
                    } else {
                        self.show_blocks_window = true;
                    }
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Min chunk size (characters):");
                let upper = self.max_normal_size.max(self.min_normal_size + 1);
                ui.add(
                    egui::Slider::new(&mut self.min_normal_size, MIN_ALLOWED_NORMAL_MIN..=upper)
                        .step_by(10.0)
                        .suffix(" chars"),
                );
            });

            ui.horizontal(|ui| {
                ui.label("Max chunk size (characters):");
                let lower = self.min_normal_size.max(MIN_ALLOWED_NORMAL_MIN);
                ui.add(
                    egui::Slider::new(&mut self.max_normal_size, lower..=6000)
                        .step_by(50.0)
                        .suffix(" chars"),
                );
            });

            ui.horizontal(|ui| {
                ui.label("Max structural chunk size (characters):");
                let lower = self.max_normal_size.max(MIN_ALLOWED_NORMAL_MIN);
                ui.add(
                    egui::Slider::new(&mut self.max_structural_size, lower..=10000)
                        .step_by(100.0)
                        .suffix(" chars"),
                );
            });

            ui.horizontal(|ui| {
                ui.label("Min heading chunk size (characters):");
                let upper = self.min_normal_size.max(self.min_heading_size + 1);
                ui.add(
                    egui::Slider::new(&mut self.min_heading_size, MIN_ALLOWED_NORMAL_MIN..=upper)
                        .step_by(10.0)
                        .suffix(" chars"),
                );
            });

            self.normalize_bounds();

            if ui.button("Run chunking").clicked() {
                self.run_chunking();
            }

            ui.separator();
            ui.label(format!(
                "Status: {} (min {} / max {} / structural {} / min heading {} chars)",
                self.status, self.min_normal_size, self.max_normal_size, self.max_structural_size, self.min_heading_size
            ));
            if let Some(duration) = self.last_duration {
                ui.label(format!("Last run: {:.3}s", duration));
            }
            if let Some(duration) = self.extraction_duration {
                ui.label(format!("  Extract phase: {:.3}s", duration));
            }
            if let Some(duration) = self.sentence_duration {
                ui.label(format!("  Sentence phase: {:.3}s", duration));
            }
            if let Some(duration) = self.chunk_duration {
                ui.label(format!("  Chunk phase: {:.3}s", duration));
            }
            if let Some(diag) = &self.sentence_diagnostics {
                ui.label(format!(
                    "    sentence breakdown: append {:.3}s | scan {:.3}s | drain {:.3}s ({} blocks)",
                    diag.append_secs, diag.scan_secs, diag.drain_secs, diag.block_count
                ));
            }

            if !self.xml_preview.is_empty() {
                ui.collapsing("XML preview", |preview_ui| {
                    ScrollArea::vertical()
                        .id_source("xml_preview_scroll")
                        .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                        .show(preview_ui, |scroll| {
                            let mut text = self.xml_preview.clone();
                            scroll.add(
                                TextEdit::multiline(&mut text)
                                    .code_editor()
                                    .desired_rows(16)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                });
            }

            if !self.metadata_vec.is_empty() {
                ui.collapsing("Metadata", |meta_ui| {
                    ScrollArea::vertical()
                        .id_source("metadata_scroll")
                        .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                        .show(meta_ui, |scroll| {
                            for (key, values) in &self.metadata_vec {
                                if values.is_empty() {
                                    scroll.label(format!("{key}: <empty>"));
                                } else if values.len() == 1 {
                                    scroll.label(format!("{key}: {}", values[0]));
                                } else {
                                    scroll.label(format!("{key}:"));
                                    for value in values {
                                        scroll.label(format!("  - {value}"));
                                    }
                                }
                            }
                        });
                });
            }

            ui.separator();
            if let Some(summary) = &self.chunk_summary {
                ui.label(summary.describe());
            }
            ui.label(format!("Sentences detected: {}", self.sentence_count));

            ScrollArea::vertical()
                .id_source("chunk_results")
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                .show(ui, |scroll_ui| {
                    if self.chunks.is_empty() {
                        scroll_ui.label("Chunking results will appear here once processed.");
                        return;
                    }

                    for (index, chunk) in self.chunks.iter().enumerate() {
                        let base =
                            format!("#{:03} ({} chars)", index + 1, chunk.text.chars().count());
                        let mut parts = Vec::new();
                        if let Some(ref h1) = chunk.meta.heading1 {
                            if !h1.as_ref().trim().is_empty() {
                                parts.push(format!("H1: {}", summarize_heading(h1.as_ref())));
                            }
                        }
                        if let Some(ref h2) = chunk.meta.heading2 {
                            if !h2.as_ref().trim().is_empty() {
                                parts.push(format!("H2: {}", summarize_heading(h2.as_ref())));
                            }
                        }
                        parts.push(format!(
                            "Attachments: {}",
                            if chunk.meta.has_attachment {
                                "Yes"
                            } else {
                                "No"
                            }
                        ));
                        let heading = if parts.is_empty() {
                            base
                        } else {
                            format!("{base} [{}]", parts.join(" | "))
                        };

                        let rows = chunk.text.lines().count().max(6);
                        let mut text = chunk.text.clone();
                        scroll_ui.collapsing(heading, |chunk_ui| {
                            chunk_ui.add(
                                TextEdit::multiline(&mut text)
                                    .code_editor()
                                    .desired_rows(rows)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                        scroll_ui.separator();
                    }
                });
        });

        if self.show_blocks_window {
            Window::new("Extracted blocks")
                .open(&mut self.show_blocks_window)
                .resizable(true)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{} blocks loaded ({} characters total).",
                        self.blocks.len(),
                        self.blocks
                            .iter()
                            .map(|b| b.text.chars().count())
                            .sum::<usize>()
                    ));
                    ui.separator();
                    ScrollArea::both()
                        .id_source("blocks_scroll")
                        .auto_shrink([false; 2])
                        .show(ui, |scroll_ui| {
                            for (index, block) in self.blocks.iter().enumerate() {
                                let rows = block.text.lines().count().max(3);
                                let mut text = block.text.clone();
                                scroll_ui.collapsing(
                                    format!(
                                        "Block {index} <{}> ({} chars)",
                                        block.tag,
                                        block.text.chars().count()
                                    ),
                                    |block_ui| {
                                        if !block.attrs.is_empty() {
                                            let attrs = block
                                                .attrs
                                                .iter()
                                                .map(|(k, v)| format!("{k}={v}"))
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            block_ui.label(attrs);
                                        }
                                        block_ui.add(
                                            TextEdit::multiline(&mut text)
                                                .code_editor()
                                                .desired_rows(rows)
                                                .desired_width(f32::INFINITY),
                                        );
                                    },
                                );
                            }
                        });
                });
        }
    }
}

#[derive(Debug, Clone)]
struct ChunkSummary {
    chunk_count: usize,
    min_len: usize,
    max_len: usize,
    avg_len: f32,
}

impl ChunkSummary {
    fn from_sections(chunks: &[ChunkedSection]) -> Self {
        if chunks.is_empty() {
            Self {
                chunk_count: 0,
                min_len: 0,
                max_len: 0,
                avg_len: 0.0,
            }
        } else {
            let lengths: Vec<usize> = chunks.iter().map(|c| c.text.chars().count()).collect();
            let chunk_count = lengths.len();
            let min_len = *lengths.iter().min().unwrap();
            let max_len = *lengths.iter().max().unwrap();
            let avg_len = lengths.iter().sum::<usize>() as f32 / chunk_count as f32;
            Self {
                chunk_count,
                min_len,
                max_len,
                avg_len,
            }
        }
    }

    fn describe(&self) -> String {
        if self.chunk_count == 0 {
            "No chunks produced.".into()
        } else {
            format!(
                "{} chunks | min: {} | max: {} | avg: {:.1}",
                self.chunk_count, self.min_len, self.max_len, self.avg_len
            )
        }
    }
}
#[derive(Clone)]
struct Block {
    tag: String,
    attrs: HashMap<String, String>,
    text: String,
}

struct ExtractedData {
    xml: String,
    metadata_vec: Vec<(String, Vec<String>)>,
    metadata_map: HashMap<String, Vec<String>>,
    blocks: Vec<Block>,
}

struct BlockContext {
    tag: String,
    attrs: HashMap<String, String>,
    text: String,
}

fn sentences_from_blocks(
    blocks: &[Block],
    fallback_paragraph_limit: usize,
) -> (Vec<SentenceUnit>, SentenceDiagnostics) {
    let mut units = Vec::new();
    let mut buffer = String::new();
    let mut context = SectionContext::default();
    let mut current_tag: Option<String> = None;
    let mut block_count = 0usize;
    let mut append_duration = Duration::ZERO;
    let mut scan_duration = Duration::ZERO;
    let mut drain_duration = Duration::ZERO;
    let total_start = Instant::now();

    for block in blocks {
        let text = block.text.trim();
        if text.is_empty() {
            continue;
        }
        block_count += 1;

        match block.tag.as_str() {
            "h1" => {
                context.heading1 = Some(Rc::new(text.to_string()));
                context.heading2 = None;
            }
            "h2" => {
                context.heading2 = Some(Rc::new(text.to_string()));
            }
            _ => {}
        }

        context.in_attachment = is_attachment_block(block);

        let append_start = Instant::now();
        if !buffer.is_empty() && !ends_with_whitespace(&buffer) {
            buffer.push(' ');
        }
        buffer.push_str(text);
        append_duration += append_start.elapsed();

        let sentence_tag = if block.tag == "p" {
            if current_tag.as_deref().map(is_heading_tag).unwrap_or(false) {
                Some("p".to_string())
            } else {
                current_tag.clone()
            }
        } else {
            current_tag = Some(block.tag.clone());
            current_tag.clone()
        };

        let mut produced_in_block = false;
        loop {
            let scan_start = Instant::now();
            let sentence_end = find_sentence_end(&buffer);
            scan_duration += scan_start.elapsed();

            let Some(end) = sentence_end else {
                break;
            };

            let candidate = buffer[..end].trim();
            if candidate.is_empty() {
                buffer.drain(..end);
                continue;
            }

            units.push(SentenceUnit {
                text: candidate.to_string(),
                tag: sentence_tag.clone(),
                context: context.clone(),
            });
            produced_in_block = true;

            let drain_start = Instant::now();
            buffer.drain(..end);
            drain_duration += drain_start.elapsed();

            if buffer.capacity() > 8192 && buffer.len() < 4096 {
                buffer.shrink_to(4096);
            }
        }

        if !produced_in_block {
            let trimmed = buffer.trim();
            if !trimmed.is_empty() {
                if is_heading_tag(block.tag.as_str()) {
                    units.push(SentenceUnit {
                        text: trimmed.to_string(),
                        tag: sentence_tag.clone(),
                        context: context.clone(),
                    });
                    buffer.clear();
                    if buffer.capacity() > 8192 {
                        buffer.shrink_to(4096);
                    }
                } else if block.tag == "p" && trimmed.chars().count() > fallback_paragraph_limit {
                    units.push(SentenceUnit {
                        text: trimmed.to_string(),
                        tag: sentence_tag.clone(),
                        context: context.clone(),
                    });
                    buffer.clear();
                    if buffer.capacity() > 8192 {
                        buffer.shrink_to(4096);
                    }
                }
            }
        }
    }

    if !buffer.trim().is_empty() {
        units.push(SentenceUnit {
            text: buffer.trim().to_string(),
            tag: current_tag,
            context,
        });
    }

    (
        units,
        SentenceDiagnostics {
            block_count,
            total_secs: total_start.elapsed().as_secs_f32(),
            append_secs: append_duration.as_secs_f32(),
            scan_secs: scan_duration.as_secs_f32(),
            drain_secs: drain_duration.as_secs_f32(),
        },
    )
}

struct ChunkBounds {
    min_heading: usize,
    min_normal: usize,
    max_normal: usize,
    max_structural: usize,
}

fn find_sentence_end(buffer: &str) -> Option<usize> {
    let mut iter = buffer.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if !SENTENCE_TERMINATORS.contains(&ch) {
            continue;
        }

        if should_skip_terminator(buffer, idx, ch) {
            continue;
        }

        let mut end = idx + ch.len_utf8();
        let mut closure_iter = buffer[end..].char_indices().peekable();
        while let Some(&(_offset, next_ch)) = closure_iter.peek() {
            if SENTENCE_CLOSERS.contains(&next_ch) {
                closure_iter.next();
                end += next_ch.len_utf8();
                continue;
            }
            if next_ch.is_whitespace() {
                let mut ws_end = end + next_ch.len_utf8();
                closure_iter.next();
                while let Some(&(_off, ch_ws)) = closure_iter.peek() {
                    if ch_ws.is_whitespace() {
                        closure_iter.next();
                        ws_end += ch_ws.len_utf8();
                    } else {
                        break;
                    }
                }
                end = ws_end;
            }
            break;
        }

        return Some(end);
    }
    None
}

fn should_skip_terminator(buffer: &str, idx: usize, ch: char) -> bool {
    if ch != '.' && ch != '．' {
        return false;
    }

    let token_start = buffer[..idx]
        .rfind(|c: char| c.is_whitespace())
        .map(|pos| pos + 1)
        .unwrap_or(0);
    let token = buffer[token_start..=idx].trim();
    if token.is_empty() {
        return false;
    }

    if is_filename_dot(buffer, token_start, idx) {
        return true;
    }

    if !looks_like_enumerator(token) {
        return false;
    }

    if let Some(prev_non_ws) = buffer[..token_start]
        .chars()
        .rev()
        .find(|c| !c.is_whitespace())
    {
        if prev_non_ws.is_alphanumeric() || prev_non_ws == '.' || prev_non_ws == ',' {
            return false;
        }
    }
    true
}

fn looks_like_enumerator(token: &str) -> bool {
    if token.chars().count() > 16 {
        return false;
    }

    let mut core = token.trim();
    if !(core.ends_with('.') || core.ends_with('．')) {
        return false;
    }

    core = core
        .trim_end_matches(|c| matches!(c, '.' | '．'))
        .trim_end();
    if core.is_empty() {
        return false;
    }

    let had_paren = core.starts_with('(') || core.starts_with('（');
    if had_paren {
        core = core
            .trim_start_matches(|c| matches!(c, '(' | '（'))
            .trim_start();
        core = core
            .trim_end_matches(|c| matches!(c, ')' | '）'))
            .trim_end();
    }

    if core.is_empty() || core.chars().any(char::is_whitespace) {
        return false;
    }

    if core.chars().all(|c| c.is_ascii_alphabetic()) && core.chars().count() <= 3 {
        return true;
    }

    if core.chars().all(|c| c.is_ascii_digit() || c == '-')
        && core.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }

    if core.chars().all(is_japanese_enumerator_char) {
        return true;
    }

    false
}

fn is_japanese_enumerator_char(c: char) -> bool {
    matches!(c, '\u{30A1}'..='\u{30FE}' | '\u{3041}'..='\u{3096}')
}

fn is_filename_dot(buffer: &str, token_start: usize, dot_index: usize) -> bool {
    if dot_index <= token_start {
        return false;
    }
    let prefix = buffer[token_start..dot_index].trim();
    if prefix.is_empty() || prefix.len() > 80 {
        return false;
    }
    if !prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return false;
    }
    if !prefix.chars().any(|c| c.is_ascii_alphabetic()) {
        return false;
    }

    let rest = &buffer[dot_index + 1..];
    let mut ext_bytes = 0usize;
    let mut ext_chars = 0usize;
    for (offset, ch) in rest.char_indices() {
        if ch.is_ascii_alphanumeric() {
            ext_chars += 1;
            ext_bytes = offset + ch.len_utf8();
            if ext_chars > 6 {
                return false;
            }
        } else {
            break;
        }
    }
    if ext_chars == 0 {
        return false;
    }
    let extension = &rest[..ext_bytes];
    if !(2..=6).contains(&ext_chars) {
        return false;
    }
    if !extension.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }

    let mut candidate = String::with_capacity(prefix.len() + 1 + extension.len());
    candidate.push_str(prefix);
    candidate.push('.');
    candidate.push_str(extension);
    is_filename_token(&candidate)
}

fn aggregate_sentences(units: Vec<SentenceUnit>, bounds: &ChunkBounds) -> Vec<ChunkedSection> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;
    let mut current_meta = ChunkMetadata::default();
    let mut prev_tag: Option<String> = None;
    let mut prev_heading_tag: Option<String> = None;
    let mut prev_heading_text: Option<String> = None;
    let mut has_structural = false;

    let flush = |output: &mut Vec<ChunkedSection>,
                 buffer: &mut String,
                 len: &mut usize,
                 meta: &mut ChunkMetadata,
                 has_structural: &mut bool,
                 prev_tag: &mut Option<String>,
                 prev_heading_tag: &mut Option<String>,
                 prev_heading_text: &mut Option<String>| {
        let trimmed = buffer.trim();
        if trimmed.is_empty() {
            buffer.clear();
            *len = 0;
            *meta = ChunkMetadata::default();
            *has_structural = false;
            *prev_tag = None;
            *prev_heading_tag = None;
            *prev_heading_text = None;
            return false;
        }
        output.push(ChunkedSection {
            text: trimmed.to_string(),
            meta: meta.clone(),
        });
        buffer.clear();
        *len = 0;
        *meta = ChunkMetadata::default();
        *has_structural = false;
        *prev_tag = None;
        *prev_heading_tag = None;
        *prev_heading_text = None;
        true
    };

    let mut iter = units.into_iter().peekable();
    while let Some(unit) = iter.next() {
        let tag = unit.tag.as_deref();
        let is_heading = tag.map_or(false, |t| is_heading_tag(t));
        let is_structural = tag.map_or(false, |t| is_structural_tag(t));

        if should_skip_sentence(&unit) {
            continue;
        }

        if is_heading && current_len >= bounds.min_heading {
            let trimmed_heading = unit.text.trim();
            let heading_changed = prev_heading_tag.as_deref() != tag
                || prev_heading_text
                    .as_deref()
                    .map(|prev| prev != trimmed_heading)
                    .unwrap_or(true);
            if heading_changed {
                flush(
                    &mut chunks,
                    &mut current,
                    &mut current_len,
                    &mut current_meta,
                    &mut has_structural,
                    &mut prev_tag,
                    &mut prev_heading_tag,
                    &mut prev_heading_text,
                );
            }
        }

        let limit = if has_structural || is_structural {
            bounds.max_structural
        } else {
            bounds.max_normal
        };

        let mut addition =
            compute_addition_len(current.is_empty(), prev_tag.as_deref(), tag, &unit.text);
        if current_len > 0 && current_len + addition > limit {
            flush(
                &mut chunks,
                &mut current,
                &mut current_len,
                &mut current_meta,
                &mut has_structural,
                &mut prev_tag,
                &mut prev_heading_tag,
                &mut prev_heading_text,
            );
            addition =
                compute_addition_len(current.is_empty(), prev_tag.as_deref(), tag, &unit.text);
        }

        if addition == 0 {
            prev_tag = unit.tag.clone();
            if is_heading {
                prev_heading_tag = tag.map(|s| s.to_string());
                prev_heading_text = Some(unit.text.trim().to_string());
            } else {
                prev_heading_text = None;
            }
            continue;
        }

        let added = append_sentence(&mut current, &unit.text, prev_tag.as_deref(), tag);
        current_len += added;
        if let Some(ref h1) = unit.context.heading1 {
            current_meta.heading1 = Some(Rc::clone(h1));
        }
        if let Some(ref h2) = unit.context.heading2 {
            current_meta.heading2 = Some(Rc::clone(h2));
        }
        current_meta.has_attachment |= unit.context.in_attachment;
        if is_structural {
            has_structural = true;
        }
        prev_tag = unit.tag.clone();
        if is_heading {
            prev_heading_tag = tag.map(|s| s.to_string());
            prev_heading_text = Some(unit.text.trim().to_string());
        } else {
            prev_heading_text = None;
        }

        if let Some(next_unit) = iter.peek() {
            let next_tag = next_unit.tag.as_deref();
            let next_is_heading = next_tag.map_or(false, |t| is_heading_tag(t));
            let next_is_structural = next_tag.map_or(false, |t| is_structural_tag(t));
            let next_limit = if has_structural || next_is_structural {
                bounds.max_structural
            } else {
                bounds.max_normal
            };

            if !has_structural && !is_heading && current_len >= bounds.min_normal {
                if next_is_heading {
                    flush(
                        &mut chunks,
                        &mut current,
                        &mut current_len,
                        &mut current_meta,
                        &mut has_structural,
                        &mut prev_tag,
                        &mut prev_heading_tag,
                        &mut prev_heading_text,
                    );
                    continue;
                }

                let projected =
                    compute_addition_len(false, prev_tag.as_deref(), next_tag, &next_unit.text);
                if current_len + projected > next_limit {
                    flush(
                        &mut chunks,
                        &mut current,
                        &mut current_len,
                        &mut current_meta,
                        &mut has_structural,
                        &mut prev_tag,
                        &mut prev_heading_tag,
                        &mut prev_heading_text,
                    );
                }
            }
        }
    }

    flush(
        &mut chunks,
        &mut current,
        &mut current_len,
        &mut current_meta,
        &mut has_structural,
        &mut prev_tag,
        &mut prev_heading_tag,
        &mut prev_heading_text,
    );

    chunks
}

fn should_skip_sentence(unit: &SentenceUnit) -> bool {
    let trimmed = unit.text.trim();
    if trimmed.is_empty() {
        return true;
    }

    if looks_like_attachment_listing(trimmed) {
        return true;
    }

    false
}

fn looks_like_attachment_listing(text: &str) -> bool {
    if text.len() > 128 {
        return false;
    }

    if is_filename_token(text) {
        return true;
    }

    let mut tokens = text.split_whitespace().peekable();
    if tokens.peek().is_none() {
        return false;
    }

    let mut count = 0;
    while let Some(token) = tokens.next() {
        if !is_filename_token(token) {
            return false;
        }
        count += 1;
        if count > 16 {
            return false;
        }
    }

    count > 0
}

fn is_filename_token(token: &str) -> bool {
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\''
                | '“'
                | '”'
                | '‘'
                | '’'
                | '('
                | ')'
                | '（'
                | '）'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
        )
    });
    if trimmed.len() < 5 || trimmed.len() > 80 {
        return false;
    }

    let mut parts = trimmed.rsplitn(2, '.');
    let ext = parts.next().unwrap_or("");
    let stem = parts.next().unwrap_or("");
    if stem.is_empty() || ext.is_empty() {
        return false;
    }
    if stem.chars().all(|c| c == '.') {
        return false;
    }
    if !stem
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '/'))
    {
        return false;
    }
    if !(2..=6).contains(&ext.len()) {
        return false;
    }
    if !ext
        .chars()
        .all(|c| c.is_ascii_alphabetic() || matches!(c, '0'..='9'))
    {
        return false;
    }
    ext.chars().any(|c| c.is_ascii_alphabetic())
}

fn compute_addition_len(
    buffer_empty: bool,
    prev_tag: Option<&str>,
    current_tag: Option<&str>,
    sentence: &str,
) -> usize {
    let sentence_chars = sentence.chars().count();
    if sentence_chars == 0 {
        return 0;
    }
    if buffer_empty {
        sentence_chars
    } else if should_use_newline(prev_tag, current_tag) {
        1 + sentence_chars
    } else {
        1 + sentence_chars
    }
}

fn is_structural_tag(tag: &str) -> bool {
    matches!(
        tag,
        "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" | "code" | "pre" | "program"
    )
}

fn is_attachment_block(block: &Block) -> bool {
    matches!(block.tag.as_str(), "attachment" | "embeddedfile")
        || block.attrs.iter().any(|(key, value)| {
            contains_attachment_keyword(key) || contains_attachment_keyword(value)
        })
}

fn contains_attachment_keyword(value: &str) -> bool {
    contains_ascii_case_insensitive(value, "attachment")
        || contains_ascii_case_insensitive(value, "attached")
        || value.contains("\u{6dfb}\u{4ed8}")
        || value.contains("\u{4ed8}\u{5c5e}")
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .any(|window| {
            window
                .iter()
                .zip(needle_bytes)
                .all(|(&a, &b)| a.eq_ignore_ascii_case(&b))
        })
}

fn summarize_heading(value: &str) -> String {
    let trimmed = value.trim();
    const LIMIT: usize = 40;
    if trimmed.chars().count() <= LIMIT {
        trimmed.to_string()
    } else {
        let truncated: String = trimmed.chars().take(LIMIT.saturating_sub(3)).collect();
        format!("{truncated}...")
    }
}
fn append_sentence(
    buffer: &mut String,
    sentence: &str,
    prev_tag: Option<&str>,
    current_tag: Option<&str>,
) -> usize {
    let separator = if buffer.is_empty() {
        ""
    } else if should_use_newline(prev_tag, current_tag) {
        "\n"
    } else {
        " "
    };
    buffer.push_str(separator);
    buffer.push_str(sentence);
    separator.chars().count() + sentence.chars().count()
}

fn should_use_newline(prev_tag: Option<&str>, current_tag: Option<&str>) -> bool {
    current_tag
        .map(|tag| is_heading_tag(tag) || is_table_cell(tag))
        .unwrap_or(false)
        || prev_tag
            .map(|tag| is_heading_tag(tag) || is_table_like_tag(tag) || is_table_cell(tag))
            .unwrap_or(false)
}

fn is_heading_tag(tag: &str) -> bool {
    matches!(tag, "title")
        || (tag.len() == 2
            && tag.starts_with('h')
            && tag
                .chars()
                .nth(1)
                .map(|c| matches!(c, '1' | '2' | '3' | '4' | '5' | '6'))
                .unwrap_or(false))
}

fn is_table_like_tag(tag: &str) -> bool {
    matches!(tag, "table" | "thead" | "tbody" | "tfoot")
}

fn is_table_cell(tag: &str) -> bool {
    matches!(tag, "tr" | "th" | "td")
}

fn sanitize_numeric_entities(input: &str) -> String {
    let replaced = NUMERIC_ENTITY_RE.replace_all(input, |caps: &Captures| {
        let is_hex = !caps[1].is_empty();
        let digits = &caps[2];
        let parsed = if is_hex {
            u32::from_str_radix(digits, 16)
        } else {
            u32::from_str_radix(digits, 10)
        };
        match parsed {
            Ok(code_point) if is_valid_xml_scalar(code_point) => caps[0].to_string(),
            _ => REPLACEMENT_CHAR.to_string(),
        }
    });
    replace_invalid_scalar_chars(replaced.as_ref())
}

fn replace_invalid_scalar_chars(input: &str) -> String {
    if input.chars().all(|c| is_valid_xml_scalar(c as u32)) {
        return input.to_string();
    }
    input
        .chars()
        .map(|ch| {
            if is_valid_xml_scalar(ch as u32) {
                ch
            } else {
                REPLACEMENT_CHAR
            }
        })
        .collect()
}

fn is_valid_xml_scalar(code_point: u32) -> bool {
    matches!(code_point, 0x9 | 0xA | 0xD)
        || (0x20..=0xD7FF).contains(&code_point)
        || (0xE000..=0xFFFD).contains(&code_point)
        || (0x10000..=0x10FFFF).contains(&code_point)
}

fn append_text(buffer: &mut String, snippet: &str) {
    let trimmed = snippet.trim_matches('\u{0}').trim();
    if trimmed.is_empty() {
        return;
    }
    if !buffer.is_empty() && !ends_with_whitespace(buffer) {
        buffer.push(' ');
    }
    buffer.push_str(trimmed);
}

fn ends_with_whitespace(value: &str) -> bool {
    value
        .chars()
        .rev()
        .next()
        .map_or(false, char::is_whitespace)
}
fn extract_document(path: &Path) -> Result<ExtractedData, String> {
    let extractor = Extractor::new()
        .set_xml_output(true)
        .set_office_config(OfficeParserConfig::new())
        .set_extract_string_max_length(4_000_000);

    let path_str = path.to_string_lossy();
    let (raw_xml, metadata_raw) = match extractor.extract_file_to_string(path_str.as_ref()) {
        Ok(result) => result,
        Err(err) => {
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .eq_ignore_ascii_case("docx")
            {
                docx_xml_fallback(path, &err.to_string())
                    .map_err(|fallback_err| format!("extractous fallback failed: {fallback_err}"))?
            } else {
                return Err(format!("extractous failed: {err}"));
            }
        }
    };

    let (metadata_vec, metadata_map) = metadata_to_vec_and_map(metadata_raw);
    let xml = sanitize_numeric_entities(&raw_xml);
    let blocks = extract_blocks(&xml)?;

    Ok(ExtractedData {
        xml,
        metadata_vec,
        metadata_map,
        blocks,
    })
}

fn metadata_to_vec_and_map(
    metadata: HashMap<String, Vec<String>>,
) -> (Vec<(String, Vec<String>)>, HashMap<String, Vec<String>>) {
    let mut entries: Vec<(String, Vec<String>)> = metadata.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut map = HashMap::new();
    for (key, values) in &entries {
        map.insert(key.to_lowercase(), values.clone());
    }

    (entries, map)
}

fn extract_blocks(xml: &str) -> Result<Vec<Block>, String> {
    let mut reader = Reader::from_str(xml);
    reader.trim_text(true);
    let mut buf = Vec::new();
    let mut stack: Vec<BlockContext> = Vec::new();
    let mut blocks = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = normalize_tag(e.name().as_ref());
                if is_candidate_block(&tag) {
                    let attrs = collect_attributes(&e);
                    stack.push(BlockContext {
                        tag,
                        attrs,
                        text: String::new(),
                    });
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = normalize_tag(e.name().as_ref());
                if is_candidate_block(&tag) {
                    let attrs = collect_attributes(&e);
                    blocks.push(Block {
                        tag,
                        attrs,
                        text: String::new(),
                    });
                }
            }
            Ok(Event::Text(e)) => {
                if let Some(ctx) = stack.last_mut() {
                    if let Ok(unescaped) = e.unescape() {
                        append_text(&mut ctx.text, unescaped.as_ref());
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if let Some(ctx) = stack.last_mut() {
                    let text = String::from_utf8_lossy(e.as_ref());
                    append_text(&mut ctx.text, &text);
                }
            }
            Ok(Event::End(e)) => {
                let tag = normalize_tag(e.name().as_ref());
                if let Some(ctx) = stack.pop() {
                    if ctx.tag == tag {
                        let trimmed = ctx.text.trim();
                        if !trimmed.is_empty() {
                            blocks.push(Block {
                                tag: ctx.tag,
                                attrs: ctx.attrs,
                                text: trimmed.to_string(),
                            });
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(format!("XML parse error: {err}")),
            _ => {}
        }
        buf.clear();
    }

    Ok(blocks)
}

fn normalize_tag(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .to_lowercase()
        .split(':')
        .last()
        .unwrap_or_default()
        .to_string()
}

fn collect_attributes(start: &BytesStart) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for attr in start.attributes().with_checks(false) {
        if let Ok(attr) = attr {
            let key = String::from_utf8_lossy(attr.key.as_ref())
                .to_lowercase()
                .split(':')
                .last()
                .unwrap_or_default()
                .to_string();
            if key.is_empty() {
                continue;
            }
            let value = attr
                .unescape_value()
                .map(|cow| cow.to_lowercase())
                .unwrap_or_default();
            map.insert(key, value);
        }
    }
    map
}

fn is_candidate_block(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "section"
            | "article"
            | "body"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "ul"
            | "ol"
            | "table"
            | "tr"
            | "td"
            | "th"
            | "title"
            | "paragraph"
            | "text"
            | "attachment"
            | "embeddedfile"
    )
}

fn install_japanese_fonts(ctx: &egui::Context) {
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
