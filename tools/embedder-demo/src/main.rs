use std::convert::TryFrom;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Instant;

use calamine::{Reader, open_workbook_auto};
use chrono::Local;
use csv::{ReaderBuilder, WriterBuilder};
use eframe::egui::{
    self, Button, CentralPanel, ComboBox, FontData, FontDefinitions, FontFamily, ScrollArea,
    TextEdit,
};
use eframe::{App, CreationContext, Frame, NativeOptions};
use encoding_rs::{Encoding, SHIFT_JIS, UTF_8};
use hybred_search_rs_2::config::ONNX_STDIO_DEFAULTS;
use hybred_search_rs_2::embedder::{Embedder, EmbedderError, OnnxStdIoConfig, OnnxStdIoEmbedder};
use rfd::FileDialog;
use rust_xlsxwriter::{Workbook, XlsxError};

fn main() -> eframe::Result<()> {
    let options = NativeOptions::default();
    eframe::run_native(
        "Embedder Demo",
        options,
        Box::new(|cc| Box::new(DemoApp::new(cc))),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Text,
    Excel,
    Csv,
}

#[derive(Debug, Clone, Copy)]
enum InitMode {
    Manual,
    AutoText,
    AutoExcel,
    AutoCsv,
}

impl InitMode {
    fn status_message(self) -> &'static str {
        match self {
            InitMode::Manual => "Model initialized",
            InitMode::AutoText => "Model auto-initialized for text input",
            InitMode::AutoExcel => "Model auto-initialized for Excel input",
            InitMode::AutoCsv => "Model auto-initialized for CSV input",
        }
    }

    fn in_progress_message(self) -> &'static str {
        match self {
            InitMode::Manual => "Initializing model",
            InitMode::AutoText => "Initializing model for text input",
            InitMode::AutoExcel => "Initializing model for Excel input",
            InitMode::AutoCsv => "Initializing model for CSV input",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CsvEncoding {
    Utf8,
    ShiftJis,
}

impl CsvEncoding {
    fn label(self) -> &'static str {
        match self {
            CsvEncoding::Utf8 => "UTF-8",
            CsvEncoding::ShiftJis => "Shift_JIS",
        }
    }

    fn encoding(self) -> &'static Encoding {
        match self {
            CsvEncoding::Utf8 => UTF_8,
            CsvEncoding::ShiftJis => SHIFT_JIS,
        }
    }
}

struct DemoApp {
    model_path: String,
    tokenizer_path: String,
    runtime_path: String,
    embedding_dimension: String,
    max_tokens: String,
    status: String,
    input_text: String,
    preview_text: String,
    full_vector_text: String,
    input_excel_path: String,
    output_excel_path: String,
    excel_log: String,
    input_csv_path: String,
    output_csv_path: String,
    csv_log: String,
    csv_encoding: CsvEncoding,
    active_tab: ActiveTab,
    embedder: Option<OnnxStdIoEmbedder>,
    model_task: Option<ModelInitTask>,
}

impl DemoApp {
    fn new(cc: &CreationContext<'_>) -> Self {
        install_japanese_fallback_fonts(&cc.egui_ctx);
        let defaults = ONNX_STDIO_DEFAULTS;
        Self {
            model_path: defaults.model_path.into(),
            tokenizer_path: defaults.tokenizer_path.into(),
            runtime_path: defaults.runtime_dll_path.into(),
            embedding_dimension: defaults.embedding_dimension.to_string(),
            max_tokens: defaults.max_input_tokens.to_string(),
            status: "Model not initialized".into(),
            input_text: String::new(),
            preview_text: String::new(),
            full_vector_text: String::new(),
            input_excel_path: String::new(),
            output_excel_path: String::new(),
            excel_log: String::new(),
            input_csv_path: String::new(),
            output_csv_path: String::new(),
            csv_log: String::new(),
            csv_encoding: CsvEncoding::Utf8,
            active_tab: ActiveTab::Text,
            embedder: None,
            model_task: None,
        }
    }

    fn start_model_initialization(&mut self, mode: InitMode) -> Result<(), String> {
        if self.model_task.is_some() {
            return Err("Model initialization is already in progress".into());
        }

        let config = self.build_config()?;
        let dimension = config.dimension;
        let max_tokens = config.max_input_length;

        let (tx, rx) = mpsc::channel();
        self.status = format!(
            "{} (dim: {dimension}, max tokens: {max_tokens})",
            mode.in_progress_message()
        );
        self.preview_text.clear();
        self.full_vector_text.clear();
        self.excel_log.clear();
        self.csv_log.clear();
        self.embedder = None;

        thread::spawn(move || {
            let result = OnnxStdIoEmbedder::new(config)
                .map_err(|err| format!("failed to initialize model: {err}"));
            let _ = tx.send(result);
        });

        self.model_task = Some(ModelInitTask {
            mode,
            receiver: rx,
            dimension,
            max_tokens,
        });

        Ok(())
    }

    fn ensure_embedder(&mut self, mode: InitMode) -> Result<(), String> {
        if self.embedder.is_some() {
            return Ok(());
        }
        if self.model_task.is_none() {
            self.start_model_initialization(mode)?;
        }
        Err(mode.in_progress_message().into())
    }

    fn poll_model_task(&mut self) {
        if let Some(task) = self.model_task.take() {
            match task.receiver.try_recv() {
                Ok(result) => match result {
                    Ok(embedder) => {
                        self.embedder = Some(embedder);
                        self.status = format!(
                            "{} (dim: {}, max tokens: {})",
                            task.mode.status_message(),
                            task.dimension,
                            task.max_tokens
                        );
                        self.preview_text.clear();
                        self.full_vector_text.clear();
                        self.excel_log.clear();
                        self.csv_log.clear();
                    }
                    Err(err) => {
                        self.embedder = None;
                        self.status = format!("Model initialization failed: {err}");
                    }
                },
                Err(TryRecvError::Empty) => {
                    self.model_task = Some(task);
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.embedder = None;
                    self.status = "Model initialization worker disconnected".into();
                }
            }
        }
    }

    fn build_config(&self) -> Result<OnnxStdIoConfig, String> {
        let model_path = self.model_path.trim();
        if model_path.is_empty() {
            return Err("Model path is required".into());
        }

        let tokenizer_path = self.tokenizer_path.trim();
        if tokenizer_path.is_empty() {
            return Err("Tokenizer path is required".into());
        }

        let runtime_path = self.runtime_path.trim();
        if runtime_path.is_empty() {
            return Err("Runtime DLL path is required".into());
        }

        let dimension =
            parse_positive_usize(self.embedding_dimension.trim(), "Embedding dimension")?;
        let max_tokens = parse_positive_usize(self.max_tokens.trim(), "Max token length")?;

        Ok(OnnxStdIoConfig {
            model_path: PathBuf::from(model_path),
            tokenizer_path: PathBuf::from(tokenizer_path),
            runtime_library_path: PathBuf::from(runtime_path),
            dimension,
            max_input_length: max_tokens,
            embedding_model_id: ONNX_STDIO_DEFAULTS.embedding_model_id.into(),
            text_repr_version: ONNX_STDIO_DEFAULTS.text_repr_version.into(),
        })
    }

    fn set_excel_input_path(&mut self, path: PathBuf) {
        let output = derive_default_output_path(&path, "xlsx");
        self.input_excel_path = path.to_string_lossy().to_string();
        self.output_excel_path = output.to_string_lossy().to_string();
    }

    fn set_csv_input_path(&mut self, path: PathBuf) {
        let output = derive_default_output_path(&path, "csv");
        self.input_csv_path = path.to_string_lossy().to_string();
        self.output_csv_path = output.to_string_lossy().to_string();
    }

    fn embed_text(&mut self) {
        let text = self.input_text.trim().to_owned();
        if text.is_empty() {
            self.status = "Enter some text to embed".into();
            self.preview_text.clear();
            self.full_vector_text.clear();
            return;
        }

        if let Err(err) = self.ensure_embedder(InitMode::AutoText) {
            self.preview_text.clear();
            self.full_vector_text.clear();
            self.status = err;
            return;
        }

        let Some(embedder) = self.embedder.as_ref() else {
            self.status = "Model not available".into();
            return;
        };

        match embedder.embed(&text) {
            Ok(vector) => {
                self.preview_text = format_preview(&vector);
                self.full_vector_text = format_full(&vector);
                self.status = format!(
                    "Embedding produced {} values (showing first {})",
                    vector.len(),
                    vector.len().min(256)
                );
            }
            Err(EmbedderError::InputTooLong {
                max_length,
                actual_length,
            }) => {
                self.preview_text.clear();
                self.full_vector_text.clear();
                self.status =
                    format!("Input too long (tokens: {actual_length}, limit: {max_length})");
            }
            Err(err) => {
                self.preview_text.clear();
                self.full_vector_text.clear();
                self.status = format!("Embedding failed: {err}");
            }
        }
    }

    fn embed_excel(&mut self) {
        let input_path_value = self.input_excel_path.trim();
        if input_path_value.is_empty() {
            self.status = "Enter the input workbook path".into();
            return;
        }

        let input_path = PathBuf::from(input_path_value);
        if let Err(err) = fs::metadata(&input_path) {
            self.status = format!(
                "Input workbook `{}` is not accessible: {err}",
                input_path.display()
            );
            return;
        }

        if let Err(err) = self.ensure_embedder(InitMode::AutoExcel) {
            self.status = err.clone();
            self.excel_log = err;
            return;
        }

        let mut output_path_string = self.output_excel_path.trim().to_owned();
        if output_path_string.is_empty() {
            let default_output = derive_default_output_path(&input_path, "xlsx");
            self.output_excel_path = default_output.to_string_lossy().to_string();
            output_path_string = self.output_excel_path.clone();
        }

        let output_path = PathBuf::from(&output_path_string);
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = fs::create_dir_all(parent) {
                    self.status = format!(
                        "Failed to create output directory `{}`: {err}",
                        parent.display()
                    );
                    return;
                }
            }
        }

        let start = Instant::now();
        let result = {
            let Some(embedder) = self.embedder.as_ref() else {
                self.status = "Model not available".into();
                return;
            };
            embed_excel_file(embedder, &input_path, &output_path)
        };
        let elapsed = start.elapsed();

        match result {
            Ok(stats) => {
                self.status = format!(
                    "Excel embedding completed: {} rows written to `{}`",
                    stats.rows,
                    output_path.display()
                );
                self.excel_log = format!(
                    "Input: {}\nOutput: {}\nRows processed: {}\nEmbedding dimension: {}\nElapsed: {:.3}s",
                    input_path.display(),
                    output_path.display(),
                    stats.rows,
                    stats.dimension,
                    elapsed.as_secs_f64()
                );
            }
            Err(err) => {
                self.status = format!("Excel embedding failed: {err}");
                self.excel_log = err;
            }
        }
    }

    fn embed_csv(&mut self) {
        let input_path_value = self.input_csv_path.trim();
        if input_path_value.is_empty() {
            self.status = "Enter the input CSV path".into();
            return;
        }

        let input_path = PathBuf::from(input_path_value);
        if let Err(err) = fs::metadata(&input_path) {
            self.status = format!(
                "Input CSV `{}` is not accessible: {err}",
                input_path.display()
            );
            return;
        }

        if let Err(err) = self.ensure_embedder(InitMode::AutoCsv) {
            self.status = err.clone();
            self.csv_log = err;
            return;
        }

        let mut output_path_string = self.output_csv_path.trim().to_owned();
        if output_path_string.is_empty() {
            let default_output = derive_default_output_path(&input_path, "csv");
            self.output_csv_path = default_output.to_string_lossy().to_string();
            output_path_string = self.output_csv_path.clone();
        }

        let output_path = PathBuf::from(&output_path_string);
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = fs::create_dir_all(parent) {
                    self.status = format!(
                        "Failed to create output directory `{}`: {err}",
                        parent.display()
                    );
                    return;
                }
            }
        }

        let start = Instant::now();
        let result = {
            let Some(embedder) = self.embedder.as_ref() else {
                self.status = "Model not available".into();
                return;
            };
            embed_csv_file(embedder, &input_path, &output_path, self.csv_encoding)
        };
        let elapsed = start.elapsed();

        match result {
            Ok(stats) => {
                self.status = format!(
                    "CSV embedding completed: {} rows written to `{}`",
                    stats.rows,
                    output_path.display()
                );
                self.csv_log = format!(
                    "Input: {}\nOutput: {}\nRows processed: {}\nEmbedding dimension: {}\nElapsed: {:.3}s",
                    input_path.display(),
                    output_path.display(),
                    stats.rows,
                    stats.dimension,
                    elapsed.as_secs_f64()
                );
            }
            Err(err) => {
                self.status = format!("CSV embedding failed: {err}");
                self.csv_log = err;
            }
        }
    }

    fn show_text_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("Input text to embed:");
        ui.add(
            TextEdit::multiline(&mut self.input_text)
                .desired_width(f32::INFINITY)
                .desired_rows(6),
        );

        if ui
            .add(Button::new("Embed text").min_size(egui::vec2(160.0, 30.0)))
            .clicked()
        {
            self.embed_text();
        }

        ui.separator();
        self.show_status(ui);

        ui.separator();
        ui.label("Vector preview (first 256 values):");
        ScrollArea::vertical()
            .id_source("preview_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.preview_text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(12)
                        .interactive(false),
                );
            });

        ui.separator();
        ui.label("Vector output (all values):");
        ScrollArea::vertical()
            .id_source("vector_full_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.full_vector_text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(10)
                        .interactive(false),
                );
            });
    }

    fn show_excel_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Provide an Excel file with one text column. Embeddings are appended as extra columns.",
        );

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Input workbook:");
            ui.add(TextEdit::singleline(&mut self.input_excel_path).desired_width(360.0));
            if ui.button("Browse...").clicked() {
                if let Some(path) = FileDialog::new()
                    .add_filter("Excel files", &["xlsx"])
                    .pick_file()
                {
                    self.set_excel_input_path(path);
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("Output workbook:");
            ui.add(TextEdit::singleline(&mut self.output_excel_path).desired_width(360.0));
            if ui.button("Auto").clicked() {
                let trimmed = self.input_excel_path.trim();
                if !trimmed.is_empty() {
                    let candidate = derive_default_output_path(Path::new(trimmed), "xlsx");
                    self.output_excel_path = candidate.to_string_lossy().to_string();
                }
            }
        });

        if ui
            .add(Button::new("Embed Excel").min_size(egui::vec2(160.0, 30.0)))
            .clicked()
        {
            self.embed_excel();
        }

        ui.separator();
        self.show_status(ui);

        ui.separator();
        ui.label("Excel log:");
        ScrollArea::vertical()
            .id_source("excel_log_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.excel_log)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .interactive(false),
                );
            });
    }

    fn show_csv_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("Select a CSV file, choose its encoding, then embed the text column.");

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Input CSV:");
            ui.add(TextEdit::singleline(&mut self.input_csv_path).desired_width(360.0));
            if ui.button("Browse...").clicked() {
                if let Some(path) = FileDialog::new()
                    .add_filter("CSV files", &["csv"])
                    .pick_file()
                {
                    self.set_csv_input_path(path);
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("Encoding:");
            ComboBox::from_id_source("csv_encoding")
                .selected_text(self.csv_encoding.label())
                .show_ui(ui, |ui| {
                    for option in [CsvEncoding::Utf8, CsvEncoding::ShiftJis] {
                        ui.selectable_value(&mut self.csv_encoding, option, option.label());
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("Output CSV:");
            ui.add(TextEdit::singleline(&mut self.output_csv_path).desired_width(360.0));
            if ui.button("Auto").clicked() {
                let trimmed = self.input_csv_path.trim();
                if !trimmed.is_empty() {
                    let candidate = derive_default_output_path(Path::new(trimmed), "csv");
                    self.output_csv_path = candidate.to_string_lossy().to_string();
                }
            }
        });

        if ui
            .add(Button::new("Embed CSV").min_size(egui::vec2(160.0, 30.0)))
            .clicked()
        {
            self.embed_csv();
        }

        ui.separator();
        self.show_status(ui);

        ui.separator();
        ui.label("CSV log:");
        ScrollArea::vertical()
            .id_source("csv_log_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.csv_log)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .interactive(false),
                );
            });
    }

    fn show_status(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Status:");
            ui.monospace(&self.status);
        });
    }
}

impl App for DemoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        self.poll_model_task();
        CentralPanel::default().show(ctx, |ui| {
            ScrollArea::vertical()
                .id_source("main_scroll")
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    ui.heading("ONNX Embedder Demo");
                    ui.label("Configure the model, then embed text, Excel, or CSV content.");

                    ui.separator();
                    ui.group(|ui| {
                        ui.heading("Model settings");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Model path:");
                            ui.add(TextEdit::singleline(&mut self.model_path).desired_width(400.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Tokenizer path:");
                            ui.add(
                                TextEdit::singleline(&mut self.tokenizer_path).desired_width(400.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Runtime DLL:");
                            ui.add(
                                TextEdit::singleline(&mut self.runtime_path).desired_width(400.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Embedding dimension:");
                            ui.add(
                                TextEdit::singleline(&mut self.embedding_dimension)
                                    .desired_width(100.0),
                            );
                            ui.label("Max tokens:");
                            ui.add(TextEdit::singleline(&mut self.max_tokens).desired_width(100.0));
                        });

                        if ui
                            .add(Button::new("Initialize model").min_size(egui::vec2(180.0, 30.0)))
                            .clicked()
                        {
                            if let Err(err) = self.start_model_initialization(InitMode::Manual) {
                                self.status = err;
                            }
                        }
                    });

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.active_tab, ActiveTab::Text, "Text input");
                        ui.selectable_value(&mut self.active_tab, ActiveTab::Excel, "Excel input");
                        ui.selectable_value(&mut self.active_tab, ActiveTab::Csv, "CSV input");
                    });

                    ui.separator();
                    match self.active_tab {
                        ActiveTab::Text => self.show_text_tab(ui),
                        ActiveTab::Excel => self.show_excel_tab(ui),
                        ActiveTab::Csv => self.show_csv_tab(ui),
                    }
                });
        });
    }
}

fn parse_positive_usize(value: &str, field: &str) -> Result<usize, String> {
    if value.is_empty() {
        return Err(format!("{field} is required"));
    }
    let parsed = value
        .parse::<usize>()
        .map_err(|_| format!("{field} must be a positive integer"))?;
    if parsed == 0 {
        return Err(format!("{field} must be greater than zero"));
    }
    Ok(parsed)
}

struct ExcelProcessResult {
    rows: usize,
    dimension: usize,
}

struct CsvProcessResult {
    rows: usize,
    dimension: usize,
}

struct ModelInitTask {
    mode: InitMode,
    receiver: Receiver<Result<OnnxStdIoEmbedder, String>>,
    dimension: usize,
    max_tokens: usize,
}

fn embed_excel_file(
    embedder: &dyn Embedder,
    input_path: &Path,
    output_path: &Path,
) -> Result<ExcelProcessResult, String> {
    let mut workbook = open_workbook_auto(input_path)
        .map_err(|err| format!("failed to open `{}`: {err}", input_path.display()))?;

    let range = workbook
        .worksheet_range_at(0)
        .ok_or_else(|| "workbook does not contain any worksheets".to_string())?
        .map_err(|err| format!("failed to read first worksheet: {err}"))?;

    let mut rows = Vec::new();
    for row in range.rows() {
        let text = row
            .get(0)
            .map(|cell| cell.to_string())
            .unwrap_or_default()
            .trim()
            .to_owned();
        rows.push(text);
    }

    if rows.is_empty() {
        return Err("input workbook contains no rows".into());
    }

    let text_refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let embeddings = embedder
        .embed_batch(&text_refs)
        .map_err(|err| format!("embedding failed: {err}"))?;

    if embeddings.len() != rows.len() {
        return Err(format!(
            "expected {} embeddings but got {}",
            rows.len(),
            embeddings.len()
        ));
    }

    let dimension = embeddings
        .first()
        .map(|vector| vector.len())
        .unwrap_or_else(|| embedder.info().dimension);

    if dimension == 0 {
        return Err("embedding vectors are empty".into());
    }

    for (idx, vector) in embeddings.iter().enumerate() {
        if vector.len() != dimension {
            return Err(format!(
                "embedding length mismatch at row {} (expected {}, got {})",
                idx + 1,
                dimension,
                vector.len()
            ));
        }
    }

    let mut workbook_out = Workbook::new();
    {
        let worksheet = workbook_out.add_worksheet();

        worksheet
            .write_string(0, 0, "text")
            .map_err(|err| map_xlsx_error("write header", err))?;

        for col in 0..dimension {
            let header = format!("emb_{col}");
            let col_index = excel_column_index(col + 1)?;
            worksheet
                .write_string(0, col_index, &header)
                .map_err(|err| map_xlsx_error("write header", err))?;
        }

        for (row_idx, (text, vector)) in rows.iter().zip(embeddings.iter()).enumerate() {
            worksheet
                .write_string((row_idx + 1) as u32, 0, text)
                .map_err(|err| map_xlsx_error("write text cell", err))?;
            for (col_idx, value) in vector.iter().enumerate() {
                let col_index = excel_column_index(col_idx + 1)?;
                worksheet
                    .write_number((row_idx + 1) as u32, col_index, f64::from(*value))
                    .map_err(|err| {
                        format!(
                            "write embedding at row {}, column {} failed: {err}",
                            row_idx + 1,
                            col_idx + 1
                        )
                    })?;
            }
        }
    }

    workbook_out
        .save(output_path)
        .map_err(|err| map_xlsx_error("save workbook", err))?;

    Ok(ExcelProcessResult {
        rows: rows.len(),
        dimension,
    })
}

fn embed_csv_file(
    embedder: &dyn Embedder,
    input_path: &Path,
    output_path: &Path,
    encoding: CsvEncoding,
) -> Result<CsvProcessResult, String> {
    let codec = encoding.encoding();

    let bytes = fs::read(input_path)
        .map_err(|err| format!("failed to read `{}`: {err}", input_path.display()))?;
    let (decoded, _, had_decode_errors) = codec.decode(&bytes);
    if had_decode_errors {
        return Err(format!(
            "failed to decode `{}` as {}",
            input_path.display(),
            encoding.label()
        ));
    }
    let mut csv_input = decoded.into_owned();
    if csv_input.starts_with('\u{feff}') {
        csv_input.remove(0);
    }

    let mut reader = ReaderBuilder::new()
        .has_headers(false)
        .from_reader(csv_input.as_bytes());

    let mut rows = Vec::new();
    for (index, record) in reader.records().enumerate() {
        let record = record.map_err(|err| format!("failed to read record {}: {err}", index + 1))?;
        let text = record.get(0).unwrap_or("").trim().to_owned();
        rows.push(text);
    }

    if rows.is_empty() {
        return Err("input CSV contains no rows".into());
    }

    drop(reader);

    let text_refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let embeddings = embedder
        .embed_batch(&text_refs)
        .map_err(|err| format!("embedding failed: {err}"))?;

    if embeddings.len() != rows.len() {
        return Err(format!(
            "expected {} embeddings but got {}",
            rows.len(),
            embeddings.len()
        ));
    }

    let dimension = embeddings
        .first()
        .map(|vector| vector.len())
        .unwrap_or_else(|| embedder.info().dimension);

    if dimension == 0 {
        return Err("embedding vectors are empty".into());
    }

    for (idx, vector) in embeddings.iter().enumerate() {
        if vector.len() != dimension {
            return Err(format!(
                "embedding length mismatch at row {} (expected {}, got {})",
                idx + 1,
                dimension,
                vector.len()
            ));
        }
    }

    let mut buffer = Vec::new();
    {
        let mut writer = WriterBuilder::new()
            .has_headers(false)
            .from_writer(&mut buffer);

        let mut header = Vec::with_capacity(dimension + 1);
        header.push("text".to_string());
        for index in 0..dimension {
            header.push(format!("emb_{index}"));
        }
        writer
            .write_record(&header)
            .map_err(|err| format!("failed to write CSV header: {err}"))?;

        for (text, vector) in rows.iter().zip(embeddings.iter()) {
            let mut record = Vec::with_capacity(vector.len() + 1);
            record.push(text.to_string());
            record.extend(vector.iter().map(|value| format_embedding_value(*value)));
            writer
                .write_record(&record)
                .map_err(|err| format!("failed to write CSV row: {err}"))?;
        }

        writer
            .flush()
            .map_err(|err| format!("failed to finalize CSV writer: {err}"))?;
    }

    let csv_utf8 =
        String::from_utf8(buffer).map_err(|err| format!("invalid UTF-8 output: {err}"))?;
    let (encoded, _, had_encode_errors) = codec.encode(&csv_utf8);
    if had_encode_errors {
        return Err(format!(
            "output contains characters not representable in {}",
            encoding.label()
        ));
    }

    fs::write(output_path, encoded.as_ref())
        .map_err(|err| format!("failed to write `{}`: {err}", output_path.display()))?;

    Ok(CsvProcessResult {
        rows: rows.len(),
        dimension,
    })
}

fn map_xlsx_error(context: &str, err: XlsxError) -> String {
    format!("{context} failed: {err}")
}

fn excel_column_index(index: usize) -> Result<u16, String> {
    u16::try_from(index).map_err(|_| {
        format!(
            "column index {} exceeds supported Excel column limit",
            index
        )
    })
}

fn derive_default_output_path(input_path: &Path, extension: &str) -> PathBuf {
    let parent = input_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(PathBuf::new);
    let stem = input_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("embedded");
    let timestamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let mut candidate = if parent.as_os_str().is_empty() {
        PathBuf::from(format!("{stem}_embed_{timestamp}.{extension}"))
    } else {
        parent.join(format!("{stem}_embed_{timestamp}.{extension}"))
    };

    let mut counter = 1;
    while candidate.exists() {
        let suffix = format!("{stem}_embed_{timestamp}_{counter}.{extension}");
        candidate = if parent.as_os_str().is_empty() {
            PathBuf::from(&suffix)
        } else {
            parent.join(&suffix)
        };
        counter += 1;
    }

    candidate
}

fn format_embedding_value(value: f32) -> String {
    format!("{value:.6}")
}

fn format_preview(vector: &[f32]) -> String {
    if vector.is_empty() {
        return String::new();
    }
    vector
        .iter()
        .take(256)
        .collect::<Vec<_>>()
        .chunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .map(|value| format!("{value:>10.6}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_full(vector: &[f32]) -> String {
    if vector.is_empty() {
        return String::new();
    }
    vector
        .iter()
        .enumerate()
        .map(|(idx, value)| format!("{idx:04}: {value:.12}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn install_japanese_fallback_fonts(ctx: &egui::Context) {
    if let Some(data) = load_cjk_font_data() {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("jp_fallback".into(), FontData::from_owned(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "jp_fallback".into());
        }
        ctx.set_fonts(fonts);
    }
}

fn load_cjk_font_data() -> Option<Vec<u8>> {
    for path in candidate_font_paths() {
        if let Ok(data) = fs::read(&path) {
            return Some(data);
        }
    }
    None
}

fn candidate_font_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Ok(custom) = env::var("EMBEDDER_DEMO_FONT") {
        paths.push(PathBuf::from(custom));
    }

    if let Ok(windir) = env::var("WINDIR") {
        let fonts_dir = Path::new(&windir).join("Fonts");
        for candidate in ["YuGothM.ttc", "YuGothB.ttc", "msgothic.ttc", "meiryo.ttc"] {
            paths.push(fonts_dir.join(candidate));
        }
    }

    for candidate in [
        "/System/Library/Fonts/Hiragino Sans W3.ttc",
        "/System/Library/Fonts/Hiragino Sans W6.ttc",
        "/Library/Fonts/Osaka.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "fonts/NotoSansJP-Regular.otf",
    ] {
        paths.push(PathBuf::from(candidate));
    }

    paths
}
