use extractous::Extractor;
fn main() {
    let mut extractor = Extractor::new().set_extract_string_max_length(0);
    let (text, _meta) = extractor
        .extract_file_to_string("tests/fixtures/documents/word/headings_depth_2.docx")
        .unwrap();
    println!("len={} unique_whitespace={} contains_null={}", text.len(), text.chars().all(|c| c.is_whitespace()), text.contains('\0'));
}
