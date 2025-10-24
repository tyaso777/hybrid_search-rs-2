# Agent Instructions (Rust, TDD + PR)

## 1. 概要
このプロジェクトは **BM25 + ベクター検索（Exact / HNSW）** を組み合わせたハイブリッド検索システムを構築する機能を提供するものです。
ユーザーが任意のテキスト／PDF／Office文書などを指定することで、それを構造化チャンク化して、検索・閲覧・分析を可能にします。

- **モジュール化設計**により、埋め込みモデル・検索エンジン・ストレージを差し替え可能。 
- **社内認証統合**や**安全なデータ更新**など、実運用に耐える設計を採用。

---

## 2. 機能一覧と目的

※TODO：未Update
| モジュール | 主な目的 | 詳細 |
|-------------|-----------|------|

---

## 3. 各モジュールの仕様（要約）

### 🧩 0.0 DocumentReadingService

**レイヤー**: アプリケーション層

**目的**: ファイル読み込み処理全体を統制し、呼び出し側に統一されたインターフェースを提供する。

**責務**
- Corpus Store インスタンスのメソッドを通じてメタデータにアクセス
- ファイルの content_hash を計算
- Corpus Store に既存データがあるか確認（Corpus Store インスタンスのメソッド経由）
- 既存データがある場合、その file_type_handler を取得・比較
- DocumentReaderFactory でファイル形式に対応する file_type_handler を確認
- 同じ DocumentReader の場合はスキップ、異なる場合は再処理
- DocumentReaderFactory から DocumentReader インスタンスを取得
- DocumentReader.read() の実行
- Factory 情報と Reader 情報を Document に追記
- 完成した Document を呼び出し側に返す

**処理フロー**

```
1. ファイルパスを受け取る
2. ファイルの content_hash を計算
3. corpus_store.find_by_content_hash(content_hash) でメタデータを問い合わせ
4. 既存データが見つかる場合：
   a. 既存の file_type_handler を取得
   b. 現在のファイル形式に対応する file_type_handler（DocumentReaderFactory から取得）と比較
   c. 同じ DocumentReader である場合：
      - ファイルは既に同じ DocumentReader で処理済み
      - 処理結果は変わらない
      - 処理スキップ（既存 Document 情報を返すか、キャッシュ通知を返す）
   d. 異なる DocumentReader の場合：
      - 新しい DocumentReader で再処理
      - 新しい Document を生成
5. 既存データが見つからない場合：
   a. ファイル形式に対応する DocumentReaderFactory を呼び出し
   b. DocumentReader インスタンスを取得
6. ファイルパスを指定して DocumentReader インスタンスを初期化
7. DocumentReader.read() を呼び出して Document を取得
8. Factory 情報と Reader 情報を Document に追記（document_reader_info）
9. Document を返す
```

**インターフェース**
- `new(corpus_store: &CorpusStore) → Result<Self, Error>`: Corpus Store インスタンスを指定して Service インスタンスを初期化
- `read(file_path: &str) → Result<Document, ReaderError>`: ファイルパスを指定して、処理を実行し Document を返す

**ライフサイクル**

DocumentReadingService は文書追加機能の実行中に保持され、複数ファイルの処理に使い回します。Corpus Store と異なり、検索時には不要です：

```rust
// 文書追加時
let corpus_store = CorpusStore::open(corpus_store_path)?;
let service = DocumentReadingService::new(&corpus_store)?;

for file_path in file_list {
  let document = service.read(file_path)?;
  // ...
}
// 文書追加処理終了後、service は不要

// 検索時（別のタイミング）
// DocumentReadingService は使用しない
let results = corpus_store.search(query)?;
```

**Corpus Store と DocumentReadingService のライフサイクル比較**

| | Corpus Store | DocumentReadingService |
|--|---|---|
| 保持期間 | 起動～終了まで長寿命 | 文書追加処理中のみ |
| 用途 | 文書追加・検索の両方 | 文書追加のみ |
| 複数ファイル処理 | N/A | 同じインスタンスで複数ファイル処理 |

**注記**: DocumentReadingService の実装は Corpus Store の仕様確定後に行う。Corpus Store のメタデータスキーマ（`find_by_content_hash()`, `get_metadata()` 等）に依存するため、先に Corpus Store 仕様を詳細化した上で実装する。

---

### 🧩 0.1 DocumentReaderFactory

**目的**: ファイル形式を判定して、適切な DocumentReader インスタンスを生成する。

**責務**
- ファイル形式（MIME type または拡張子）の判定
- 形式に応じた DocumentReader 実装クラスの選択
- ファイルパスを指定して DocumentReader インスタンスを初期化
- DocumentReader インスタンスを返す

**インターフェース**
- `create(file_path: &str) → Result<Box<dyn DocumentReader>, FactoryError>`: ファイルパスから DocumentReader インスタンスを生成

**後方互換性ポリシー**

DocumentReaderFactory は複数バージョンの実装を内包し、以下のアプローチで後方互換性を確保します：

- **複数バージョンの Reader を保持**: v1, v2, ... の実装をすべて保持
- **デフォルトバージョンを指定**: 新規ファイル処理は最新バージョン（e.g., v2）を使用
- **明示的なバージョン指定対応**: 必要に応じて旧バージョン（e.g., v1）で再処理可能
- **Corpus Store との連携**: `factory_version` を記録することで、「どのバージョンで処理されたか」を追跡可能

例：
```
新ファイル処理 → factory_version: v2 で処理・記録
古いデータの再処理 → factory_version: v1 のデータを検出 → v2 で再処理
```

これにより、既存の Corpus Store データを活用しながら、新しい実装にアップグレード可能になります。

**Factory ID とバージョン**

DocumentReaderFactory が生成した DocumentReader により処理されたドキュメントには、以下の Factory 情報を付与します：

```
document_reader_info: {
  factory_id: String,                // Factory の識別子（e.g., "default", "custom-handler"）
  factory_version: u32,              // Factory のバージョン
  file_type_handler: String,         // ファイル形式ごとのハンドラー識別子
}
```

例：
```
factory_id: "default"
factory_version: 2
file_type_handler: "docx-handler:v1"
```

これにより、後に「古い factory v1 で処理されたドキュメントを、新しい factory v2 で再処理する」という判定が可能になります。

**初版対応フォーマット**
- **Word** (.docx): ネイティブ見出しスタイルから章構造抽出
- **PowerPoint** (.pptx): スライドごとにテキスト抽出
- **Excel** (.xlsx): シートごと、セル内容を抽出
- **PDF** (.pdf): テキスト抽出（テキストベースのPDFのみ、画像PDF は OCR 対象外）
- **HTML** (.html, .htm): タグから構造抽出、テキスト抽出
- **CSV** (.csv): 行・列構造を保持してテキスト化
- **JSON** (.json): キー・値構造を保持してテキスト化
- **Markdown** (.md): セクション構造を抽出してテキスト化
- **Plain Text** (.txt): そのまま読み込み

---

### 🧩 0.2 DocumentReader

**目的**: 各種ファイル形式からテキストを抽出し、構造・エンコーディング検知を Strategy に委譲する。

**責務**
- ファイル形式に応じたテキスト抽出
- StructureExtractionStrategy を委譲先として利用（呼び出し側で注入）
- EncodingDetectionStrategy を委譲先として利用（呼び出し側で注入）
- 抽出結果とメタデータを Document オブジェクトに詰め込む
- ファイル全体の content_hash（SHA256）を計算して Document に含める
- Document を返す

**初版対応フォーマット**

各ファイル形式に対応した DocumentReader 実装クラスが存在します：

| ファイル形式 | 実装クラス | 抽出対象 |
|-------------|----------|--------|
| Word (.docx) | DocxDocumentReader | 段落、見出し、テーブル |
| PDF (.pdf) | PdfDocumentReader | テキスト、アウトラインツリー（テキストベースPDFのみ） |
| PowerPoint (.pptx) | PowerPointDocumentReader | スライド内テキスト、ノート |
| Excel (.xlsx) | ExcelDocumentReader | セル内容、シート構造 |
| HTML (.html) | HtmlDocumentReader | タグ内テキスト、構造タグ |
| Markdown (.md) | MarkdownDocumentReader | 見出し、段落、リスト構造 |
| CSV (.csv) | CsvDocumentReader | 行・列データ |
| JSON (.json) | JsonDocumentReader | キー・バリュー階層 |
| Plain Text (.txt) | PlainTextDocumentReader | テキスト全体、ヒューリスティック構造抽出（オプション） |

**ページ区切りの定義**

ページ区切りの扱いは DocumentReader の内部実装で判定されます。最終的な Document メタデータには ページ区切り情報は含めません：

- **PowerPoint のスライド**: コンテンツの意味ある単位として各セグメントの page_info に記録
- **Word, PDF**: 物理的な区切りに過ぎないため page_info には記録しない（各セグメント = P1 扱い）
- **CSV, JSON, Markdown, HTML, Plain Text, Excel**: ページ概念なし（各セグメント = P1 扱い）

各 Reader 実装は、対応するファイル形式に最適化された処理ロジックを持ちます。

**DocumentReader インターフェース**
- `read() → Result<Document, ReaderError>`: ファイルを読み込み、Document オブジェクトを返す（ファイルパスは初期化時に指定）

**Document 出力形式**

```
Document {
  segments: Vec<TextSegment> {
    {
      text: String,                           // このセグメント内のテキスト
      struct_path: String,                    // 構造パス（e.g., "1", "1.1", "1.1.1"）
      struct_info: {
        type: String,                         // 要素の種別（"chapter", "section", "subsection"）
        label: String,                        // 完全なラベル（e.g., "第1章 背景"）
        id: String,                           // 要素ID
      },
      page_info: Option<{
        start_page: usize,                    // ページが意味ある場合のみ設定
        end_page: usize,
      }>,
    },
    // 複数セグメント...
  },
  
  metadata: {
    file_name: String,
    file_path: String,
    file_type: String,                        // "word", "excel", "pptx", "pdf", "html", "csv", "json", "markdown", "text"
    content_hash: String,                     // SHA256（重複排除判定用）
    file_size: usize,                         // ファイルサイズ（バイト）
    created_at: DateTime,
    modified_at: Option<DateTime>,
    
    // ファイルレベルの検知メタデータ
    title_detected: Option<String>,           // タイトル（メタデータまたは最初の見出しから検知）
    subject_detected: Option<String>,         // 主題（Word, Excel等のメタデータから検知）
    language_detected: Option<String>,        // 言語（ファイル形式の言語設定から検知）
    charset_declared: Option<String>,         // ファイルが宣言しているcharset（HTML, XMLから検知）
  },
  
  extraction_strategies: {
    structure_extraction_strategy: Option<StructureExtractionStrategyInfo>,
    encoding_detection_strategy: Option<EncodingDetectionStrategyInfo>,
  },
  
  encoding_detected: String,                  // 検知結果のエンコーディング名（e.g., "utf-8", "shift-jis"）
  
  attachment_info: {
    has_attachments: bool,
    attachment_count: usize,
    attached_doc_ids: Vec<String>,           // 添付されているドキュメントIDの一覧
  },
  
  parent_info: {
    attached_to_doc_id: Option<String>,      // 親ドキュメントID（添付の場合のみ）
    original_attachment_name: Option<String>, // 添付ファイル名
  }
}
```

**TextSegment の詳細**

各セグメントは以下の情報を保有します：

- **text**: セグメント内の実際のテキスト（非テキスト部分は除外）
- **struct_path**: 構造内のパス（e.g., "1-2-1"）。ページベースの場合は "page:5" なども可能
- **struct_info**: 所属する構造要素の情報
- **page_info**: ページベースのファイル（PDF, PPT）の場合のみ設定。テキストベースのファイル（Word）では Optional

**利点**

- Chunker が segment 単位で処理可能（各 segment = 1チャンク候補）
- 検索結果が「第1.1項の3-5ページ」と正確に返せる
- raw_text は不要に（segments から復元可能）

**doc_id の決定**

`doc_id` は DocumentReader の出力には含まれず、呼び出し側（Service または Corpus Store 管理層）が戦略に基づいて割り当てます。例：
- ファイルパス + タイムスタンプ
- UUID
- カスタムルール

Corpus Store は `content_hash` を用いて重複排除の判定を行います。

**エラーハンドリング**
- ファイル形式未対応、ファイル読み込み失敗、パース失敗等を適切に報告
- テキスト抽出失敗時は raw_text は empty でもよいが、その旨を戻り値に反映

**将来実装**
- OCR対応（画像PDFをテキスト化）
- 追加ファイル形式（その他の構造化ファイル形式）

**初版で実装スコープ外**
- OCR機能
- 複雑な表構造の保持（Excel のセル結合や複雑なレイアウトは単純テキスト化）
- 画像・図表の抽出

---

### 🧩 0.3 StructureExtractionStrategy

**目的**: 文書の章・節などの構造をどのように抽出するかを実装し、同時にどの戦略を使ったかを記録・追跡する。

**責務**
- 実装クラス（NativeStructureExtractor, HeuristicRegexExtractor等）が構造抽出ロジックを持つ
- DocumentReader はこれらの Strategy を委譲先として利用
- 抽出後に「どの戦略を使ったか」を StructureExtractionStrategyInfo メタデータとして記録

**ファイル形式ごとの実装**

各ファイル形式に対応した Structure Extraction Strategy 実装が存在します：

| ファイル形式 | 対応 Strategy 実装 | 抽出方法 |
|-------------|-----------------|--------|
| Word (.docx) | DocxStructureExtractionStrategy | ネイティブ見出しスタイルから抽出 |
| PDF (.pdf) | PdfStructureExtractionStrategy | アウトラインツリー / 見出しから抽出 |
| PowerPoint (.pptx) | PowerPointStructureExtractionStrategy | スライド単位での構造 |
| Excel (.xlsx) | ExcelStructureExtractionStrategy | シート / 行単位での構造 |
| HTML (.html) | HtmlStructureExtractionStrategy | タグ（h1, h2等）から抽出 |
| Markdown (.md) | MarkdownStructureExtractionStrategy | 見出し（#, ##等）から抽出 |
| CSV (.csv) | CsvStructureExtractionStrategy | 行単位での構造 |
| JSON (.json) | JsonStructureExtractionStrategy | キー・バリュー階層から抽出 |
| Plain Text (.txt) | PlainTextStructureExtractionStrategy | ヒューリスティック推測（オプション） |

各 Strategy は DocumentReader に依存性注入されます。

**StrategyInfo 形式（抽出結果を記録）**

```
StructureExtractionStrategyInfo {
  source: String,                    // "native" | "heuristic"
  methods: Vec<String>,              // 使用したメソッド
  version: u32,                      // 戦略のバージョン
  consensus_info: Option<ConsensusInfo>,
}

ConsensusInfo {
  methods_results: Vec<(String, String)>,  // [(method_name, result), ...]
  agreement: bool,                         // すべての方法が同じ結果か
  selected_result: String,                 // 合議から選ばれた結果
  selection_criteria: String,              // 選定基準
}
```

**source の種類**
- `"native"`: Word スタイル、PDF アウトラインなど、ファイル形式のネイティブ構造情報から抽出
- `"heuristic"`: 正規表現、キーワードマッチングなどで推測

**抽出結果フォーマット（StructureElement）**

```
StructureElement {
  id: String,                               // 要素の一意識別子（e.g., "elem_1"）
  type: String,                             // 要素の種別（e.g., "chapter", "section", "subsection"）
  label: String,                            // 完全なラベルパス（e.g., "第1章 背景/第2項 意義"）
  hierarchy_path: String,                   // 数値パス（e.g., "1-2"）
  parent_id: Option<String>,                // 親要素 ID
  hierarchy_consistency: {
    is_consistent: bool,                    // 階層法則と矛盾していないか
    consistency_issues: Vec<String>,        // 矛盾があれば列挙
    extraction_signals: {
      pattern_ambiguity: bool,              // テキストパターンが曖昧か
      multiple_interpretations: bool,       // 複数の解釈が可能か
      hierarchy_violations: bool,           // 階層法則と矛盾しているか
    }
  },
  metadata: {
    raw_text_patterns: Vec<String>,         // 抽出元のテキストパターン
    extraction_strategy: String,            // 使用した戦略（e.g., "native:word-styles:v1"）
  }
}
```

---

### 🧩 0.4 EncodingDetectionStrategy

**目的**: ファイルのエンコーディングをどのように判定したかを記録・追跡する。

**責務**
- 実装クラスがエンコーディング検知ロジックを持つ
- DocumentReader はこれらの Strategy を委譲先として利用
- 検知後に「どの戦略を使ったか」を EncodingDetectionStrategyInfo メタデータとして記録

**ファイル形式ごとの実装**

各ファイル形式に対応した Encoding Detection Strategy 実装が存在します：

| ファイル形式 | 対応 Strategy 実装 | 検知方法 |
|-------------|-----------------|--------|
| Word (.docx) | DocxEncodingDetectionStrategy | UTF-8 固定（ネイティブ） |
| PDF (.pdf) | PdfEncodingDetectionStrategy | chardet / encoding_rs 自動検知 |
| PowerPoint (.pptx) | PowerPointEncodingDetectionStrategy | UTF-8 固定（ネイティブ） |
| Excel (.xlsx) | ExcelEncodingDetectionStrategy | UTF-8 固定（ネイティブ） |
| HTML (.html) | HtmlEncodingDetectionStrategy | meta charset / BOM 検知 |
| Markdown (.md) | MarkdownEncodingDetectionStrategy | chardet 自動検知 |
| CSV (.csv) | CsvEncodingDetectionStrategy | BOM / chardet 検知 |
| JSON (.json) | JsonEncodingDetectionStrategy | UTF-8 / UTF-16 BOM 検知 |
| Plain Text (.txt) | PlainTextEncodingDetectionStrategy | chardet / encoding_rs 自動検知 |

各 Strategy は DocumentReader に依存性注入されます。

---

## Corpus Store との契約

DocumentReadingService が正常に動作するために、Corpus Store は以下のメソッドを実装する必要があります。

### 必須メソッド

| メソッド | 用途 | 説明 |
|---------|------|------|
| `find_by_content_hash(hash: &str) → Result<Option<DocumentMetadata>>` | 既存ドキュメント確認 | content_hash で既に処理済みのドキュメント情報を取得 |
| `get_metadata() → Result<StoreMetadata>` | Store メタデータ取得 | current_factory_version や factory_version_policy を取得 |

これらのメソッドは DocumentReadingService の仕様に基づいています。Corpus Store 実装時は、これらのメソッドを優先実装してください。

---

### 🧩 1. Embedder

**目的**: テキスト（またはテキストの塊）を受け取り、高次元ベクトルを返す。

**責務**
- テキスト → ベクトル変換のみ
- テキスト前処理、メタデータ管理は呼び出し側の責務

**インターフェース**
- `embed(text: &str) → Vec<f32>`: 単一のテキスト（複数行テキスト塊含む）をベクトル化
- `embed_batch(texts: &[&str]) → Result<Vec<Vec<f32>>, EmbedderError>`: 複数テキストをバッチ埋め込み。プロバイダが最適化対応可能なメソッド
- `info() → EmbedderInfo`: モデルID、次元数、プロバイダ情報を返す

**マルチプロバイダ対応**
- **ONNX + StdIO（デフォルト）**: ローカル完結、低レイテンシー、単一マシン用
- **ONNX + HTTP**: HTTP経由でONNX推論サーバーと通信、スケーラビリティ向上、分散対応

初版では上記2つのプロバイダを実装対象とします。

**外部クラウドプロバイダについて**
- Azure OpenAI、OpenAI等の外部クラウドサービスは **将来実装予定** として、初版では実装スコープ外とします
- 今後の要件に応じて追加実装可能な設計を心がけます

**設定例**
- プロバイダの選択（onnx / http / azure など）
- プロバイダ固有設定（モデルパス、エンドポイント、API キーなど）
- `embedding_model_id` の明示指定

**呼び出し側の流れ**
```
1. テキスト前処理（正規化、切り詰め、augmentation等）
2. Embedder.embed(final_text) 呼び出し
3. embedding_model_id と text_repr_version を記録
4. ベクトル + メタ情報を Corpus Store に保存
```

**エラーハンドリング**
- 入力長超過、プロバイダ初期化失敗、実行時エラー等を適切に報告
- リトライ、フォールバック等の処理は呼び出し側で実施

**将来拡張**
- ストリーミング埋め込み
- プロバイダの動的切り替え

---

### 🧩 2. Chunker
- **目的**: ドキュメントを検索単位に分割。
- **機能**:
  - 段落／トークン数単位での分割。
  - 章・節などの構造情報を付与。
  - `augment_profile` によりタイトルやメタデータを付加。
- **出力例**:
  ```json
  { "chunk_id": 42, "doc_id": "D123", "struct_path": "1.2 背景", "body_text": "..." }
  ```
- **将来拡張**:
  - PDF/Wordなどの構造抽出、OCR統合。

---

### 🧩 3. Corpus Store（正本検索DB）
- **目的**: 検索対象の正本を保持（チャンク、メタデータ、テキスト、テキストのhash）。Exact検索・HNSW派生インデックス・BM25倒置の共通母体。ベクトル（埋め込みの正本）＋どのようにベクトルを構築したか（モデルID＋ベクトル対象テキストの構築方法（テキストにどのようにメタデータを追加したか、もしくはしていないかという情報））も保持する。
- **機能**:
  - mmap対応の行列保存（FP32/FP16）。
  - `cache_key` 比較で差分再埋め込み。
  - `text_hash` 比較で差分再埋め込み。
  - `manifest` 切替による論理アトミック更新。
- **将来拡張**:
  - Embeddingバージョン管理、スナップショット検索。

  メモ
  - どのDocumentReaderFactoryを使ったかの情報も保持すると良さそう
  - どのDocumentReaderFactoryを使ったかは、最初v1を使った後で、その後のファイルにはv2を使って、という可能性もあるよね。「どのDocumentReaderFactoryを使ったかの情報も保持すると良さそう」であり、それはFactoryは常に最新版を使うとか、DB内では固定する　などをDBごとに設定できて、そういうDBのメタデータをDocumentReaderOrchestratorが読み込むと良いのかな
---

### 🧩 4. BM25 Engine
- **目的**: 高速・高精度な単語ベース検索。
- **機能**:
  - トークン化・倒置インデックス構築。
  - TF/IDF正規化＋BM25スコアリング。
- **将来拡張**:
  - フレーズ検索、synonym展開。

---

### 🧩 5. Hybrid Engine
- **目的**: BM25とベクター検索を統合。
- **機能**:
  - スコア正規化（minmax/zscore）。
  - 重み付き合成 `fusion_score = w_bm25*bm25_norm + w_vec*vec_norm`。
  - 別出力モード（fusion / split / both）。
- **将来拡張**:
  - reranker統合、cross-encoder適用。

---

### 🧩 6. Filter & Facet
- **目的**: メタデータ／属性での検索絞込。
- **機能**:
  - Roaring Bitmapによる高速AND/OR交差。
  - 動的ファセット（件数集計）。
  - ACL統合（ユーザー権限による可視制御）。
- **将来拡張**:
  - 時系列フィルタ、ハイパーカーディナリティ対応。

---

### 🧩 7. Auth & ACL
- **目的**: 社内環境との認証統合。
- **機能**:
  - OIDC/SAMLによるSSO。
  - Windows統合認証（SSPI）またはLinux PAM。
  - グループ→ロールマッピング、ACL制御。
- **将来拡張**:
  - SCIM同期、自動ロール更新。

---

### 🧩 8. API / CLI / UI
- **目的**: 外部からの操作。
- **機能**:
  - `/search/documents` `/search/chunks` `/embed` `/info`。
  - CLIコマンド：`init`, `ingest`, `reindex`, `doctor`。
- **将来拡張**:
  - Web UIダッシュボード、リアルタイムモニタリング。

---

### 🧩 9. Maintenance Tools
- **目的**: システム整合性と安定運用。
- **機能**:
  - `manifest` 切替（アトミック）。
  - `doctor` による stale 検知・修復提案。
  - `wal.log` による復旧。
- **将来拡張**:
  - 自動heal機能、diffレポート出力。

---

## 4. 将来的な拡張
- Reranker統合（Cross-Encoder）  
- 複数言語対応（LangID＋多言語モデル）  
- 知識グラフ連携（メタ情報からリンク探索）  
- Web管理コンソール  
- Pluginアーキテクチャ（外部検索エンジン追加）

---

## 5. 開発方針
- **疎結合・テスト駆動**：すべてのモジュールは単体でテスト可能。
- **契約主導開発（Contract-First）**：JSONスキーマ／Traitインターフェースを先に固定。
- **性能と安全性**：manifest切替・WAL・Roaringによる高速かつ安全な検索。
- **ローカル完結可能**：Docker／Podman不要でも動作する。

## 6. 変更時のルール

- Read and follow AGENT_INSTRUCTIONS.md, CONTRIBUTING.md, .github/pull_request_template.md.
- Practice **TDD**: write/adjust a failing test first, then implement, then refactor.
- Keep code `rustfmt` and `clippy` clean (`-D warnings`).
- Write comments and docs **in English**; use Rustdoc (`///`) for public items.
- Prefer small, composable functions. Handle error paths explicitly with `Result<T, E>`.
- Library errors: use `thiserror`; CLI-level errors: use `anyhow`.
- Avoid new dependencies unless necessary; justify in the PR and update docs/lockfiles.
- Keep public APIs backward-compatible unless the PR is marked **breaking** with release notes.

**Deliverables per task**
1. Tests (failing → passing)
2. Implementation
3. Short CHANGELOG entry (if user-facing)
4. PR description explaining rationale and trade-offs

**Quality gates (non-negotiable)**
- Format: `cargo fmt -- --check`
- Lint: `cargo clippy --all-targets --all-features -- -D warnings`
- Tests: `cargo test --all-features` (or `cargo nextest run`)
- Coverage (Windows/macOS/Linux): `cargo llvm-cov --workspace --html` (LCOV if needed)
- Security & licenses: `cargo audit`, `cargo deny check`

See `CONTRIBUTING.md` for details.
