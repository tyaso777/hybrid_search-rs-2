# ハイブリッド検索システム 仕様書

## 開発ルール

- AGENT_INSTRUCTIONS.md, CONTRIBUTING.md, .github/pull_request_template.mdを読み、それに沿って開発してください。

## 概要

本システムは、**BM25 検索**と**ベクター検索（HNSW / Exact）**を統合したハイブリッド検索基盤であり、
社内ドキュメントを対象に、高速・高精度な全文検索と柔軟なフィルタリングを提供する。

- **構造認識**：ドキュメント内の章・節を認識し、検索品質を向上。
- **安全更新**：差分更新・manifest切替・WALによる堅牢性。
- **共通ベクトルストア**：Exact/HNSWの両方で利用可能な正本ベクトルを保持。
- **社内認証統合**：Active Directory / Entra ID 等の社内アカウントで認証。
- **フォルダ単位運用**：フォルダを指定するだけで初期化・再読込・整合性チェックを自動判別。

---

## 1. データ構造

### チャンク情報（store.db）

| カラム | 内容 |
|--------|------|
| chunk_id | 一意ID |
| doc_id | 元ドキュメントID |
| body_text | 抽出済み本文 |
| struct_path | 章・節情報（例：1.2.3 背景） |
| title | タイトル |
| augment_profile | 増強テンプレートID |
| augment_overrides | 手動補正JSON |
| embed_version | 埋め込みテンプレのバージョン |
| text_hash | 増強後テキストのハッシュ |
| embed_cache_key | モデルID等を含めた合成ハッシュ |
| updated_at | 最終更新日時 |

**目的**：章付与などを含む増強テキストをハッシュ化し、再埋め込み要否を自動判定。

---

## 2. ベクトル格納構造

### 共通ベクトルDB（Canonical Store）

- Exact検索・派生構築の元となる正本ベクトルを保持。
- Reprごとに行列ファイルとして管理（mmap前提）。
- FP32/FP16対応、l2_normalized フラグを保持。

#### メタ情報
| カラム | 内容 |
|--------|------|
| repr_id | 表現ID（body_v1 など） |
| chunk_id | チャンクID |
| model_id | モデル名（例：e5-large-v2） |
| embed_version | 埋め込み版 |
| dim | 次元数 |
| dtype | 型（FP32/FP16） |
| text_hash | 埋め込み対象テキストハッシュ |
| cache_key | モデル・テンプレ含む完全ハッシュ |
| status | registered / stale / missing |

---

### エンジン派生インデックス（Derived Index）

- 共通DBから派生して構築される近似検索構造。
  - HNSW / IVF / PQ などを自由に選択。
- 状態は vector_registry.db で管理。
- manifest により有効セグメントをアトミック切替。

---

## 3. 検索機能

### モード
- document：ドキュメント単位で集約（既定）
- chunk：チャンク単位でスニペット表示
- both：両方返却（評価・比較用）

### ハイブリッド統合
```
fusion_score = w_bm25 * bm25_norm + w_vec * vec_norm
```

- 正規化方式：minmax / zscore / auto
- 出力形式：fusion（統合スコア）、split（分離）、both（両方）

### フィルタリング
- メタデータを Roaring Bitmap などで自動索引化。
- AND/OR/NOT を組み合わせた複合条件に対応。
- ACLによるドキュメント可視制御を統合。

---

## 4. 埋め込みモデル管理

### 初期設定（初期化時に指定）

| 項目 | 内容 |
|------|------|
| model_id | 使用モデル |
| dim | ベクトル次元 |
| provider | onnx-local / orama / openai |
| l2_normalize | Cosine前提の正規化 |
| max_batch | 埋め込みバッチ数 |
| timeout_ms | タイムアウト閾値 |

### モデル更新
- embed_version を上げて新モデルへ切替。
- cache_key 比較で差分再埋め込み。
- 派生インデックスは非同期で再構築。
- manifest 切替で即座に新旧入替。
- 旧状態への復帰も manifest 戻しで即時。

---

## 5. フォルダ構成と運用

```
workspace/
  config/
    engine.toml
  meta/
    manifest.json
    vector_registry.db
    wal.log
  indexes/
    bm25/
    vector/
    filters/
  store/
    packs/
    store.db
```

### 動作ルール
- 空フォルダ → 初期化ウィザード起動
- 非空フォルダ → 定義ファイルを読み込み整合性チェック
- manifest切替 は rename 一発（アトミック更新）
- doctorコマンド により破損・stale件数を診断

---

## 6. 認証・ユーザー管理

### 認証方式

| 環境 | 方式 |
|------|------|
| Webブラウザ | OIDC / SAML (Entra ID, Okta, ADFS 等) |
| ローカルCLI | OS統合認証（Windows SSPI / Linux PAM） |
| 閉域環境 | OSユーザー照合のみで動作可能 |

### ユーザー管理
- 初回アクセスで JIT（Just-In-Time）登録。
- 定期同期（SCIM / LDAP）対応。
- グループ → ロール マッピング設定（例：SearchAdmins → admin）。
- ACLと統合して検索結果をフィルタ。

---

## 7. 更新・整合性保証

- manifest 切替：論理アトミックなインデックス入替。
- WAL：中断・障害時も安全復旧。
- stale 判定：cache_key 比較で再計算最小化。
- 部分成功許容：Exact は常に利用可能。
- 監査ログ：認証・検索・出力操作を記録。

---

## 8. 性能目標

| 項目 | 目標値 |
|------|--------|
| クエリp95 | < 100ms（1Mチャンク） |
| フィルタ交差 | < 10ms |
| 取り込みスループット | ≥ 50MB/s |
| 起動時間 | < 5s |

---

## 9. 運用CLI例

| コマンド | 内容 |
|-----------|------|
| init --home <path> | フォルダ初期化または定義読込 |
| doctor --home <path> | 整合性診断 |
| reindex --repr header_v1 | 指定reprの派生インデックス再構築 |
| migrate --dry-run | マイグレーション試算 |
| print-config | 現在設定の表示 |

---

## 10. 拡張計画

- スナップショット検索（過去manifest参照）
- Multi-vector統合（reprごとの再ランク）
- HNSW/Exact間の自動フェイルオーバ
- Web UIでの章つき検索結果表示
- ローカルONNXモデルのホットスワップ

---

## まとめ

| 軸 | 方針 |
|----|------|
| データ保持 | 正本は共通DBに、派生はエンジン側に保持 |
| 更新 | 差分＋manifest切替＋WALで安全化 |
| モデル | 初期決定、version管理で切替 |
| 検索 | BM25＋ベクトル＋フィルタの融合検索 |
| 認証 | 社内SSO・OS統合認証を基盤とする |
| 運用 | フォルダ指定で自動判断、CLIで保守 |
