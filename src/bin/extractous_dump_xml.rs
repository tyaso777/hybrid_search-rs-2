use extractous::{Extractor, OfficeParserConfig};
use hybred_search_rs_2::extractous_fallback::docx_xml_fallback;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let base = Path::new("tests/fixtures/documents");
    if !base.exists() {
        eprintln!("fixtures directory not found: {}", base.display());
        return Ok(());
    }

    let mut files = collect_files(base)?;
    files.sort();

    let office_config = OfficeParserConfig::new();

    let extractor = Extractor::new()
        .set_office_config(office_config)
        .set_xml_output(true)
        .set_extract_string_max_length(4_000_000);

    let mut output = String::new();
    for path in files {
        let relative = path.strip_prefix(base).unwrap_or(&path);
        output.push_str(&format!("===== {} =====\n", relative.display()));
        match extractor.extract_file_to_string(path.to_string_lossy().as_ref()) {
            Ok((xml, metadata)) => {
                output.push_str(&format!("XML (len={}):\n", xml.len()));
                if xml.is_empty() {
                    output.push_str("<empty>\n");
                } else {
                    output.push_str(xml.trim_end());
                    output.push('\n');
                }
                output.push_str("Metadata:\n");
                output.push_str(&format!("{:?}\n\n", metadata));
            }
            Err(err) => {
                let err_msg = err.to_string();
                if is_docx(&path) {
                    match docx_xml_fallback(&path, &err_msg) {
                        Ok((xml, metadata)) => {
                            output.push_str(&format!(
                                "<< fallback docx parser used due to extractous error: {err_msg} >>\n"
                            ));
                            output.push_str(&format!("XML (len={}):\n", xml.len()));
                            if xml.is_empty() {
                                output.push_str("<empty>\n");
                            } else {
                                output.push_str(xml.trim_end());
                                output.push('\n');
                            }
                            output.push_str("Metadata:\n");
                            output.push_str(&format!("{:?}\n\n", metadata));
                        }
                        Err(fallback_err) => {
                            output.push_str(&format!("<ERROR: {err_msg}>\n"));
                            output.push_str(&format!("<FALLBACK ERROR: {fallback_err}>\n\n"));
                        }
                    }
                } else {
                    output.push_str(&format!("<ERROR: {err_msg}>\n\n"));
                }
            }
        }
    }

    let results_dir = Path::new("tests/results");
    fs::create_dir_all(results_dir)?;
    let output_path = results_dir.join("extractous_results_xml.txt");
    let mut file = fs::File::create(&output_path)?;
    file.write_all(output.as_bytes())?;
    println!("wrote {}", fs::canonicalize(&output_path)?.display());
    Ok(())
}

fn collect_files(base: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(base) {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.push(entry.path().to_path_buf());
        }
    }
    Ok(files)
}

fn is_docx(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("docx"))
        .unwrap_or(false)
}
