use chrono::{DateTime, Utc};

/// Rich representation of a parsed document.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub segments: Vec<TextSegment>,
    pub structure: Vec<StructureElement>,
    pub metadata: DocumentMetadata,
    pub extraction_strategies: ExtractionStrategies,
    pub encoding_detected: String,
    pub attachment_info: AttachmentInfo,
    pub parent_info: ParentInfo,
    pub document_reader_info: DocumentReaderInfo,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExtractionStrategies {
    pub structure_extraction_strategy: Option<StructureExtractionStrategyInfo>,
    pub encoding_detection_strategy: Option<EncodingDetectionStrategyInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextSegment {
    pub text: String,
    pub struct_path: String,
    pub struct_info: SegmentStructInfo,
    pub page_info: Option<PageSegmentInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegmentStructInfo {
    pub element_type: String,
    pub label: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageSegmentInfo {
    pub start_page: usize,
    pub end_page: usize,
}

impl PageSegmentInfo {
    pub fn new(start_page: usize, end_page: usize) -> Self {
        Self {
            start_page,
            end_page,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructureElement {
    pub id: String,
    pub element_type: String,
    pub label: String,
    pub hierarchy_path: String,
    pub parent_id: Option<String>,
    pub hierarchy_consistency: HierarchyConsistency,
    pub metadata: StructureElementMetadata,
}

impl Default for StructureElement {
    fn default() -> Self {
        Self {
            id: String::new(),
            element_type: "paragraph".into(),
            label: String::new(),
            hierarchy_path: "1".into(),
            parent_id: None,
            hierarchy_consistency: HierarchyConsistency::default(),
            metadata: StructureElementMetadata::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HierarchyConsistency {
    pub is_consistent: bool,
    pub consistency_issues: Vec<String>,
    pub extraction_signals: ExtractionSignals,
}

impl Default for HierarchyConsistency {
    fn default() -> Self {
        Self {
            is_consistent: true,
            consistency_issues: Vec::new(),
            extraction_signals: ExtractionSignals::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionSignals {
    pub pattern_ambiguity: bool,
    pub multiple_interpretations: bool,
    pub hierarchy_violations: bool,
}

impl Default for ExtractionSignals {
    fn default() -> Self {
        Self {
            pattern_ambiguity: false,
            multiple_interpretations: false,
            hierarchy_violations: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructureElementMetadata {
    pub raw_text_patterns: Vec<String>,
    pub extraction_strategy: String,
}

impl Default for StructureElementMetadata {
    fn default() -> Self {
        Self {
            raw_text_patterns: Vec::new(),
            extraction_strategy: "native".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentMetadata {
    pub file_name: String,
    pub file_path: String,
    pub file_type: String,
    pub content_hash: String,
    pub file_size: usize,
    pub created_at: DateTime<Utc>,
    pub modified_at: Option<DateTime<Utc>>,
    pub title_detected: Option<String>,
    pub subject_detected: Option<String>,
    pub language_detected: Option<String>,
    pub charset_declared: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AttachmentInfo {
    pub has_attachments: bool,
    pub attachment_count: usize,
    pub attached_doc_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParentInfo {
    pub attached_to_doc_id: Option<String>,
    pub original_attachment_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructureExtractionStrategyInfo {
    pub source: String,
    pub methods: Vec<String>,
    pub version: u32,
    pub consensus_info: Option<ConsensusInfo>,
}

impl Default for StructureExtractionStrategyInfo {
    fn default() -> Self {
        Self {
            source: "native".into(),
            methods: vec!["plain-text".into()],
            version: 1,
            consensus_info: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EncodingDetectionStrategyInfo {
    pub source: String,
    pub methods: Vec<String>,
    pub version: u32,
    pub consensus_info: Option<ConsensusInfo>,
}

impl Default for EncodingDetectionStrategyInfo {
    fn default() -> Self {
        Self {
            source: "native".into(),
            methods: vec!["utf-8".into()],
            version: 1,
            consensus_info: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConsensusInfo {
    pub methods_results: Vec<(String, String)>,
    pub agreement: bool,
    pub selected_result: String,
    pub selection_criteria: String,
}

impl Default for ConsensusInfo {
    fn default() -> Self {
        Self {
            methods_results: Vec::new(),
            agreement: true,
            selected_result: "utf-8".into(),
            selection_criteria: "default".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentReaderInfo {
    pub factory_id: String,
    pub factory_version: u32,
    pub file_type_handler: String,
}
