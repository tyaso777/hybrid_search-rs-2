# hybred-search-rs-2

Hybrid search playground focused on BM25 + vector retrieval backed by ONNX Runtime embeddings.

## Implemented Components

### Embedder Library (`src/embedder`)
- `OnnxStdIoEmbedder`: loads ONNX models locally via ONNX Runtime (CPU build) and Hugging Face tokenizers.
  - Handles tokenization, padding, attention masks, and mean pooling to produce deterministic document embeddings.
  - Supports configurable model path, tokenizer path, ONNX runtime DLL path, dimension, and maximum token length.
  - Validates configuration, enforces input-length limits, and reports detailed errors (`EmbedderError`).
- `OnnxHttpEmbedder`: currently a deterministic mock to represent HTTP-based providers (placeholder for future work).
- Common traits & types: `Embedder`, `EmbedderInfo`, `ProviderKind` for provider-agnostic integration.

### CLI Utility (`src/bin/embed_cli.rs`)
- Simple command-line tool to sanity-check embedding generation.
- Uses the same embedder configuration as the GUI by default and prints vector length plus sample values.
- Usage: `cargo run --bin embed_cli [optional text...]`.

### Desktop GUI (`tools/embedder-demo`)
- `eframe`/`egui` based desktop app to interactively load models and embed text.
  - Input fields for model path, tokenizer path, ONNX runtime DLL, embedding dimension, and token limit.
  - Buttons to initialize the model and embed arbitrary text; status updates display success or errors immediately.
  - Displays a formatted preview (first 256 values) and the full embedding vector in scrollable panels.
  - Includes Japanese font fallback helper for proper rendering of CJK text.
- Launch with `cargo run -p embedder-demo`.

## Runtime & Model Layout
- Default paths expect:
  - ONNX model & tokenizer under `models/ruri-v3-onnx/`.
  - ONNX Runtime DLL under `bin/onnxruntime-win-x64-1.23.1/lib/onnxruntime.dll` (CPU build).
- Adjust the paths in the GUI or CLI if you place models/runtime elsewhere.

### Configuration Defaults
- `src/config.rs` provides shared defaults (`ONNX_STDIO_DEFAULTS`, `default_stdio_config()`).
- Update that file to change paths/dimensions once and reuse across CLI/GUI/tests.

### Converting Hugging Face Models to ONNX
1. **Prepare environment**
   ```bash
   python -m venv .venv
   source .venv/bin/activate  # Windows: .venv\Scripts\activate
   pip install --upgrade pip
   pip install optimum[onnxruntime] transformers torch
   ```
2. **Export the model**
   ```bash
   python -m optimum.exporters.onnx --model <huggingface-model-id> ./onnx-model
   ```
   - For encoder embeddings (e.g. sentence transformers), ensure `task=text-embedding` or supply `--optimize O1`.
   - If the model uses sentencepiece/tokenizer files, copy the generated `tokenizer.json` / `tokenizer.model` alongside `model.onnx`.
3. **Validate with onnxruntime**
   ```bash
   python - <<'PY'
   import onnxruntime as ort, numpy as np
   session = ort.InferenceSession("onnx-model/model.onnx")
   inputs = session.get_inputs()[0].name
   print(session.run(None, {inputs: np.zeros((1, 8), dtype=np.int64)}))
   PY
   ```
4. **Integrate**
   - Move `model.onnx` and tokenizer assets under `models/<name>/`.
   - Update `src/config.rs` defaults if you want the project to target the new model by default.
   - For GPU builds, export with the desired execution provider (`--provider CUDAExecutionProvider`) and ensure the matching ONNX Runtime binary is installed.



## Document Extraction (Extractous)

The `extractous_dump` helper (`src/bin/extractous_dump.rs`) uses [Extractous](https://crates.io/crates/extractous) to parse DOCX/PDF and other rich formats.
Extractous wraps Apache Tika via GraalVM native-image, so a one-time native build is required before `cargo run --bin extractous_dump` will succeed.

### Install prerequisites
1. **Visual Studio Build Tools 2022 – C++ desktop workload**
   Install the **「C++ によるデスクトップ開発」** workload (MSVC v143, Windows 10/11 SDK).
2. **GraalVM CE 23.0.1**
   Download the Windows x64 archive (e.g. `graalvm-community-jdk-23.0.1_windows-x64_bin.zip`) and extract it under `bin/`, resulting in:
   ```
   bin/
     graalvm-community-jdk-23.0.1_windows-x64_bin/
       graalvm-community-openjdk-23.0.1+11.1/
         bin/java.exe
         bin/native-image.cmd
   ```

### Build the native Tika libraries
From the project root, run the following in a Visual Studio Developer Command Prompt (PowerShell example):

```powershell
$graal = (Resolve-Path "bin/graalvm-community-jdk-23.0.1_windows-x64_bin/graalvm-community-openjdk-23.0.1+11.1").Path
$env:JAVA_HOME = $graal
$env:GRAALVM_HOME = $graal
$env:PATH = "$graal\bin;$env:PATH"

& "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
cargo run --bin extractous_dump
```

- The first run triggers `gradlew nativeCompile`, producing `libtika_native.dll`/`.lib` under
  `target\debug\build\extractous-*\out\tika-native\build\native\nativeCompile`.
- Ensure the generated DLL/LIB files reside in `target\debug\build\extractous-*\out\libs` (copy them there if the build script did not).
- Subsequent runs of `cargo run --bin extractous_dump` reuse the generated libraries and refresh `extractous_results.txt`.

`cargo run --bin extractous_dump_xml` generates `extractous_results_xml.txt` with XHTML output (tables remain in `<table>` form).

## Development
- Core library and demo are Rust 2024 edition projects with `ort`, `tokenizers`, and `eframe` dependencies.
- Format/lint/test:
  ```
  cargo fmt
  cargo clippy --all-targets --all-features -- -D warnings
  cargo test
  ```

