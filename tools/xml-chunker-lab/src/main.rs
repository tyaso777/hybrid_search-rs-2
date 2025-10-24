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
use std::time::Instant;

static NUMERIC_ENTITY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#(x?)([0-9a-fA-F]+);").unwrap());
static SENTENCE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"[^\u{3002}\u{FF0E}\u{002E}\u{0021}\u{003F}\u{FF01}\u{FF1F}]+[\u{3002}\u{FF0E}\u{002E}\u{0021}\u{003F}\u{FF01}\u{FF1F}]*",
    )
    .expect("valid sentence regex")
});
const SENTENCE_TERMINATORS: &[char] = &[
    '\u{3002}', '\u{ff0e}', '.', '!', '?', '\u{ff01}', '\u{ff1f}',
];
const SENTENCE_CLOSERS: &[char] = &[
    '"', '\'', '\u{201d}', '\u{2019}', '\u{300d}', '\u{300f}', '\u{300b}', '\u{3009}', '\u{3011}',
    '\u{3015}', '\u{ff09}', '\u{ff3d}',
];
const REPLACEMENT_CHAR: char = '\u{FFFD}';
const MIN_CHUNK_SIZE: usize = 300;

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
    heading1: Option<String>,
    heading2: Option<String>,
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
    heading1: Option<String>,
    heading2: Option<String>,
    has_attachment: bool,
}

#[derive(Clone)]
struct ChunkedSection {
    text: String,
    meta: ChunkMetadata,
}

struct XmlChunkerApp {
    source_path: String,
    status: String,
    chunk_size: usize,
    last_duration: Option<f32>,
    sentence_count: usize,
    chunk_summary: Option<ChunkSummary>,
    chunks: Vec<ChunkedSection>,

    xml_preview: String,
    metadata_vec: Vec<(String, Vec<String>)>,
    metadata_map: HashMap<String, Vec<String>>,
    blocks: Vec<Block>,
    show_blocks_window: bool,
}

impl XmlChunkerApp {
    fn new(cc: &CreationContext<'_>) -> Self {
        install_japanese_fonts(&cc.egui_ctx);
        Self {
            source_path: String::new(),
            status: "Select a document (PDF, Word, etc.) to begin.".into(),
            chunk_size: 500,
            last_duration: None,
            sentence_count: 0,
            chunk_summary: None,
            chunks: Vec::new(),
            xml_preview: String::new(),
            metadata_vec: Vec::new(),
            metadata_map: HashMap::new(),
            blocks: Vec::new(),
            show_blocks_window: false,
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
            return false;
        }

        let path = Path::new(trimmed);
        match extract_document(path) {
            Ok(data) => {
                self.xml_preview = data.xml.lines().take(200).collect::<Vec<_>>().join("\n");
                self.metadata_vec = data.metadata_vec;
                self.metadata_map = data.metadata_map;
                self.blocks = data.blocks;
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
                false
            }
        }
    }

    fn run_chunking(&mut self) {
        if self.blocks.is_empty() {
            self.status = "Load a document before chunking.".into();
            return;
        }

        let start = Instant::now();
        let sentence_units = sentences_from_blocks(&self.blocks);
        self.sentence_count = sentence_units.len();

        if self.sentence_count == 0 {
            self.chunks.clear();
            self.chunk_summary = None;
            self.last_duration = Some(start.elapsed().as_secs_f32());
            self.status = "No sentences detected after preprocessing.".into();
            return;
        }

        let chunks = aggregate_sentences(sentence_units, self.chunk_size);
        let summary = ChunkSummary::from_sections(&chunks);
        self.last_duration = Some(start.elapsed().as_secs_f32());
        self.status = format!(
            "Chunked into {} sections from {} sentences in {:.3}s.",
            chunks.len(),
            self.sentence_count,
            self.last_duration.unwrap()
        );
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
                ui.label("Max chunk size (characters):");
                ui.add(
                    egui::Slider::new(&mut self.chunk_size, MIN_CHUNK_SIZE..=800)
                        .step_by(50.0)
                        .suffix(" chars"),
                );
                ui.label(format!("Min chunk size: {MIN_CHUNK_SIZE} chars"));
            });

            if ui.button("Run chunking").clicked() {
                self.run_chunking();
            }

            ui.separator();
            ui.label(format!("Status: {}", self.status));
            if let Some(duration) = self.last_duration {
                ui.label(format!("Last run: {:.3}s", duration));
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
                                    .interactive(false)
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
                            if !h1.trim().is_empty() {
                                parts.push(format!("H1: {}", summarize_heading(h1)));
                            }
                        }
                        if let Some(ref h2) = chunk.meta.heading2 {
                            if !h2.trim().is_empty() {
                                parts.push(format!("H2: {}", summarize_heading(h2)));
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
                                    .interactive(false)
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
                                                .interactive(false)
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

fn sentences_from_blocks(blocks: &[Block]) -> Vec<SentenceUnit> {
    let mut units = Vec::new();
    let mut buffer = String::new();
    let mut context = SectionContext::default();
    let mut current_tag: Option<String> = None;
    let last_index = blocks.len().saturating_sub(1);

    for (index, block) in blocks.iter().enumerate() {
        let text = block.text.trim();
        if text.is_empty() {
            continue;
        }

        match block.tag.as_str() {
            "h1" => {
                context.heading1 = Some(text.to_string());
                context.heading2 = None;
            }
            "h2" => {
                context.heading2 = Some(text.to_string());
            }
            _ => {}
        }

        context.in_attachment = is_attachment_block(block);

        let sentence_tag = if block.tag == "p" {
            current_tag.clone()
        } else {
            current_tag = Some(block.tag.clone());
            current_tag.clone()
        };

        if !buffer.is_empty() && !ends_with_whitespace(&buffer) {
            buffer.push(' ');
        }
        buffer.push_str(text);

        loop {
            let Some(mat) = SENTENCE_RE.find(&buffer) else {
                break;
            };
            if mat.start() > 0 {
                buffer.drain(..mat.start());
                continue;
            }

            let mut end = mat.end();
            while end < buffer.len() {
                if let Some(ch) = buffer[end..].chars().next() {
                    if SENTENCE_CLOSERS.contains(&ch) {
                        end += ch.len_utf8();
                        continue;
                    }
                }
                break;
            }
            if end == 0 {
                break;
            }

            let candidate = buffer[..end].trim();
            if candidate.is_empty() {
                buffer.drain(..end);
                continue;
            }

            let last_char = candidate.chars().rev().find(|c| !c.is_whitespace());
            let terminated = last_char
                .map(|c| SENTENCE_TERMINATORS.contains(&c))
                .unwrap_or(false);

            if terminated || index == last_index {
                units.push(SentenceUnit {
                    text: candidate.to_string(),
                    tag: sentence_tag.clone(),
                    context: context.clone(),
                });
                buffer.drain(..end);
            } else {
                break;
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

    units
}

fn aggregate_sentences(units: Vec<SentenceUnit>, max_size: usize) -> Vec<ChunkedSection> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;
    let mut current_meta = ChunkMetadata::default();
    let mut prev_tag: Option<String> = None;

    let flush = |output: &mut Vec<ChunkedSection>,
                 buffer: &mut String,
                 len: &mut usize,
                 meta: &mut ChunkMetadata| {
        let trimmed = buffer.trim();
        if trimmed.is_empty() {
            buffer.clear();
            *len = 0;
            *meta = ChunkMetadata::default();
            return false;
        }
        output.push(ChunkedSection {
            text: trimmed.to_string(),
            meta: meta.clone(),
        });
        buffer.clear();
        *len = 0;
        *meta = ChunkMetadata::default();
        true
    };

    for unit in units {
        let tag = unit.tag.as_deref();
        let sentence_len = unit.text.chars().count();

        if !current.is_empty() && current_len >= MIN_CHUNK_SIZE && requires_structural_break(tag) {
            if flush(
                &mut chunks,
                &mut current,
                &mut current_len,
                &mut current_meta,
            ) {
                prev_tag = None;
            }
        }

        if !current.is_empty() && current_len + sentence_len > max_size {
            if flush(
                &mut chunks,
                &mut current,
                &mut current_len,
                &mut current_meta,
            ) {
                prev_tag = None;
            }
        }

        if sentence_len > max_size && current.is_empty() {
            chunks.push(ChunkedSection {
                text: unit.text.clone(),
                meta: ChunkMetadata {
                    heading1: unit.context.heading1.clone(),
                    heading2: unit.context.heading2.clone(),
                    has_attachment: unit.context.in_attachment,
                },
            });
            prev_tag = unit.tag;
            continue;
        }

        let added = append_sentence(&mut current, &unit.text, prev_tag.as_deref(), tag);
        current_len += added;
        prev_tag = unit.tag.clone();

        if let Some(ref heading) = unit.context.heading1 {
            current_meta.heading1 = Some(heading.clone());
        }
        if let Some(ref heading) = unit.context.heading2 {
            current_meta.heading2 = Some(heading.clone());
        }
        current_meta.has_attachment |= unit.context.in_attachment;

        if requires_structural_break(tag) && current_len >= max_size {
            if flush(
                &mut chunks,
                &mut current,
                &mut current_len,
                &mut current_meta,
            ) {
                prev_tag = None;
            }
        }
    }

    if !current.trim().is_empty() {
        chunks.push(ChunkedSection {
            text: current.trim().to_string(),
            meta: current_meta,
        });
    }

    if chunks.len() >= 2 {
        let last_len = chunks.last().unwrap().text.chars().count();
        if last_len < MIN_CHUNK_SIZE {
            if let Some(tail) = chunks.pop() {
                if let Some(mut previous) = chunks.pop() {
                    if !previous.text.ends_with('\n') {
                        previous.text.push('\n');
                    }
                    previous.text.push_str(tail.text.trim_start());
                    merge_metadata(&mut previous.meta, &tail.meta);
                    chunks.push(previous);
                } else {
                    chunks.push(tail);
                }
            }
        }
    }

    chunks
}
fn merge_metadata(base: &mut ChunkMetadata, extra: &ChunkMetadata) {
    if let Some(ref heading) = extra.heading1 {
        base.heading1 = Some(heading.clone());
    }
    if let Some(ref heading) = extra.heading2 {
        base.heading2 = Some(heading.clone());
    }
    base.has_attachment |= extra.has_attachment;
}

fn is_attachment_block(block: &Block) -> bool {
    matches!(block.tag.as_str(), "attachment" | "embeddedfile")
        || block.attrs.iter().any(|(key, value)| {
            contains_attachment_keyword(key) || contains_attachment_keyword(value)
        })
}

fn contains_attachment_keyword(value: &str) -> bool {
    let lower = value.to_lowercase();
    lower.contains("attachment")
        || lower.contains("attached")
        || lower.contains("添付")
        || lower.contains("付属")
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

fn requires_structural_break(tag: Option<&str>) -> bool {
    tag.map_or(false, |value| {
        is_heading_tag(value) || is_table_like_tag(value)
    })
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
