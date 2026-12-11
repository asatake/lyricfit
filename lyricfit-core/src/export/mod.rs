//! 整列結果を各種の形式に書き出す仕組み。
//!
//! 形式固有の処理は形式ごとのモジュールに閉じ込め、整列のロジックには混ぜない。
//! どの形式も `AlignedScore` だけを入力とする。

mod csv;
mod json;
mod kana;
mod musicxml;
mod notes;
mod quantize;
mod score;
mod smf;
mod text;

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub use csv::CsvExporter;
pub use json::{JsonExporter, JsonOptions};
pub use musicxml::{HoldStyle, MusicXmlExporter, MusicXmlOptions};
pub use notes::{JapaneseScript, UnsungNotes};
pub use score::{AlignedNote, AlignedScore, NoteLyric, ScoreWarning, ScoreWarningCode, Syllabic};
pub use smf::{SmfEncoding, SmfHoldStyle, SmfLyricsExporter, SmfLyricsOptions};
pub use text::TextExporter;

/// 書き出しのエラー。
#[derive(Debug, Error)]
pub enum ExportError {
    #[error("形式のオプションが不正です: {0}")]
    InvalidOptions(String),
    #[error("書き出し形式「{0}」は登録されていません")]
    UnknownFormat(String),
    #[error("書き出しに失敗しました: {0}")]
    Io(String),
    #[error("データの変換に失敗しました: {0}")]
    Serialize(String),
    #[error("この形式では書き出せない入力です: {0}")]
    Unsupported(String),
}

/// 形式が表現できる情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    PerNoteLyrics,
    HoldNotation,
    Syllabic,
    TempoMap,
    MultiTrack,
    Phonemes,
}

/// 形式の成熟度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportStatus {
    Stable,
    Experimental,
}

/// 形式の説明。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExporterInfo {
    pub id: String,
    pub display_name: String,
    /// ドットを含まない拡張子
    pub extensions: Vec<String>,
    pub capabilities: Vec<Capability>,
    /// 形式のオプションの JSON Schema
    pub options: Value,
    pub status: ExportStatus,
}

/// 書き出しの結果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExportReport {
    /// `ExportSink::write_file` が返した識別子
    pub files: Vec<String>,
    pub warnings: Vec<ScoreWarning>,
}

/// 書き出し先。ファイル名の stem と置き場所は実装側が決める。
pub trait ExportSink {
    /// `extension`（ドットなし）のファイルを書き、その場所を表す文字列を返す。
    fn write_file(&mut self, extension: &str, bytes: &[u8]) -> Result<String, ExportError>;
}

/// メモリに溜める書き出し先。テストや、ファイルを作らない用途向け。
#[derive(Debug, Default)]
pub struct MemorySink {
    pub files: Vec<(String, Vec<u8>)>,
}

impl ExportSink for MemorySink {
    fn write_file(&mut self, extension: &str, bytes: &[u8]) -> Result<String, ExportError> {
        self.files.push((extension.to_string(), bytes.to_vec()));
        Ok(format!("memory.{extension}"))
    }
}

/// 出力形式。
pub trait Exporter: Send + Sync {
    /// 形式の ID（例: "json"）
    fn id(&self) -> &'static str;
    fn info(&self) -> ExporterInfo;
    fn export(
        &self,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError>;
}

/// 出力形式の登録簿。
#[derive(Default)]
pub struct ExporterRegistry {
    exporters: BTreeMap<&'static str, Box<dyn Exporter>>,
}

impl ExporterRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// json、csv、text、musicxml、smf-lyrics を登録した登録簿。
    pub fn with_builtin() -> Self {
        let mut r = Self::new();
        r.register(Box::new(JsonExporter));
        r.register(Box::new(CsvExporter));
        r.register(Box::new(TextExporter));
        r.register(Box::new(MusicXmlExporter));
        r.register(Box::new(SmfLyricsExporter));
        r
    }

    /// 同じ ID があれば置き換える。
    pub fn register(&mut self, exporter: Box<dyn Exporter>) {
        self.exporters.insert(exporter.id(), exporter);
    }

    pub fn get(&self, id: &str) -> Option<&dyn Exporter> {
        self.exporters.get(id).map(|e| e.as_ref())
    }

    /// ID 順の一覧。
    pub fn list(&self) -> Vec<ExporterInfo> {
        self.exporters.values().map(|e| e.info()).collect()
    }

    pub fn export(
        &self,
        id: &str,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError> {
        self.get(id)
            .ok_or_else(|| ExportError::UnknownFormat(id.to_string()))?
            .export(score, opts, sink)
    }
}

/// オプションを持たない形式用。未知のキーは拒否する。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NoOptions {}

/// `null` は「指定なし」として既定値で読む。
pub(crate) fn parse_options<T: DeserializeOwned>(opts: &Value) -> Result<T, ExportError> {
    let value = if opts.is_null() {
        Value::Object(serde_json::Map::new())
    } else {
        opts.clone()
    };
    serde_json::from_value(value).map_err(|e| ExportError::InvalidOptions(e.to_string()))
}

pub(crate) fn options_schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

/// 整列の警告に、形式が省いた情報の警告を足す。`omitted` が空なら足さない。
pub(crate) fn warnings_with_omitted(score: &AlignedScore, omitted: &[&str]) -> Vec<ScoreWarning> {
    let mut warnings = score.warnings.clone();
    if !omitted.is_empty() {
        warnings.push(ScoreWarning {
            code: ScoreWarningCode::FormatOmitsInfo,
            phrase: None,
            note_idx: None,
            message: format!(
                "この形式は {} を出力しません。必要なら json 形式で書き出してください。",
                omitted.join("、")
            ),
        });
    }
    warnings
}

pub(crate) fn kind_str(kind: crate::align::SegmentKind) -> &'static str {
    use crate::align::SegmentKind;
    match kind {
        SegmentKind::Normal => "normal",
        SegmentKind::Hold => "hold",
        SegmentKind::SplitContinuation => "split_continuation",
        SegmentKind::Rest => "rest",
    }
}

pub(crate) fn lang_str(lang: crate::lang::Language) -> &'static str {
    match lang {
        crate::lang::Language::Ja => "ja",
        crate::lang::Language::En => "en",
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    use crate::align::SegmentKind;
    use crate::lang::Language;
    use crate::melody::{TempoChange, TimeSignatureChange};

    fn note(
        phrase: u32,
        idx: u32,
        tick: u64,
        lyric: Option<(&str, &str, SegmentKind, Option<Syllabic>)>,
    ) -> AlignedNote {
        AlignedNote {
            phrase,
            idx,
            bar: 1 + (tick / 1920) as u32,
            tick,
            dur: 480,
            pitch: 60,
            lyric: lyric.map(|(surface, reading, kind, syllabic)| NoteLyric {
                surface: surface.to_string(),
                reading: reading.to_string(),
                kind,
                syllabic,
                lang: Language::Ja,
            }),
        }
    }

    /// 通常、hold、分割後半、rest、歌詞なし、CSV で引用が要る文字を含む表記を持つ小さな楽譜。
    pub(crate) fn sample_score() -> AlignedScore {
        use SegmentKind::*;
        AlignedScore {
            language: Language::Ja,
            ppq: 480,
            tempo: vec![TempoChange {
                tick: 0,
                bpm: 120.0,
            }],
            time_signatures: vec![TimeSignatureChange {
                tick: 0,
                num: 4,
                den: 4,
            }],
            notes: vec![
                note(0, 0, 0, Some(("空", "そ", Normal, Some(Syllabic::Begin)))),
                note(0, 1, 480, Some(("", "ら", Normal, Some(Syllabic::End)))),
                note(0, 2, 960, Some(("", "", Hold, None))),
                note(0, 3, 1440, Some(("", "", Rest, None))),
                note(
                    1,
                    0,
                    1920,
                    Some(("a, \"b\"", "あ", Normal, Some(Syllabic::Single))),
                ),
                note(
                    1,
                    1,
                    2400,
                    Some(("", "い", SplitContinuation, Some(Syllabic::End))),
                ),
                note(1, 2, 2880, None),
            ],
            warnings: vec![ScoreWarning {
                code: ScoreWarningCode::RhythmChangedBySplit,
                phrase: Some(1),
                note_idx: Some(0),
                message: "フレーズ 1: 分割しました。".to_string(),
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use testutil::sample_score;

    #[test]
    fn builtin_list_is_sorted_by_id() {
        let ids: Vec<_> = ExporterRegistry::with_builtin()
            .list()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, vec!["csv", "json", "musicxml", "smf-lyrics", "text"]);
    }

    #[test]
    fn unknown_id_is_an_error() {
        let r = ExporterRegistry::with_builtin();
        let mut sink = MemorySink::default();
        let err = r
            .export("nope", &sample_score(), &Value::Null, &mut sink)
            .unwrap_err();
        assert!(matches!(err, ExportError::UnknownFormat(id) if id == "nope"));
        assert!(r.get("nope").is_none());
    }

    #[test]
    fn export_reports_file_names_and_warnings() {
        let r = ExporterRegistry::with_builtin();
        let mut sink = MemorySink::default();
        let report = r
            .export("csv", &sample_score(), &Value::Null, &mut sink)
            .expect("書き出せること");
        assert_eq!(report.files, vec!["memory.csv"]);
        assert_eq!(report.warnings.len(), 2);
        assert_eq!(sink.files.len(), 1);
    }

    fn omitted_message(id: &str, score: &AlignedScore) -> Option<String> {
        let report = ExporterRegistry::with_builtin()
            .export(id, score, &Value::Null, &mut MemorySink::default())
            .expect("書き出せること");
        assert_eq!(report.warnings[..score.warnings.len()], score.warnings[..]);
        let extra: Vec<_> = report.warnings[score.warnings.len()..].to_vec();
        assert!(extra.len() <= 1, "{extra:?}");
        extra.into_iter().next().map(|w| {
            assert_eq!(w.code, ScoreWarningCode::FormatOmitsInfo);
            assert_eq!((w.phrase, w.note_idx), (None, None));
            w.message
        })
    }

    #[test]
    fn formats_warn_about_information_they_omit() {
        let score = sample_score();
        assert_eq!(omitted_message("json", &score), None);
        let csv = omitted_message("csv", &score).expect("csv は警告すること");
        assert!(csv.contains("ppq、テンポ、拍子"), "{csv}");
        let text = omitted_message("text", &score).expect("text は警告すること");
        assert!(
            text.contains("tick、長さ、音高、syllabic、テンポ、拍子"),
            "{text}"
        );
    }

    #[test]
    fn omitted_items_follow_what_the_score_contains() {
        let mut score = sample_score();
        score.tempo.clear();
        score.time_signatures.clear();
        for n in &mut score.notes {
            if let Some(l) = &mut n.lyric {
                l.syllabic = None;
            }
        }
        let csv = omitted_message("csv", &score).expect("ppq は常に省く");
        assert!(!csv.contains("テンポ") && !csv.contains("拍子"), "{csv}");
        let text = omitted_message("text", &score).expect("音符があれば警告すること");
        assert!(!text.contains("syllabic"), "{text}");
        assert!(!text.contains("テンポ") && !text.contains("拍子"), "{text}");

        score.notes.clear();
        assert_eq!(omitted_message("text", &score), None);
    }

    #[test]
    fn unknown_option_keys_are_rejected() {
        let r = ExporterRegistry::with_builtin();
        let mut sink = MemorySink::default();
        for id in ["json", "csv", "text"] {
            let err = r
                .export(id, &sample_score(), &json!({"bogus": 1}), &mut sink)
                .unwrap_err();
            assert!(matches!(err, ExportError::InvalidOptions(_)), "{id}");
        }
    }

    #[test]
    fn info_carries_option_schema() {
        let infos = ExporterRegistry::with_builtin().list();
        let json = infos
            .iter()
            .find(|i| i.id == "json")
            .expect("json があること");
        assert!(json.options["properties"]["pretty"].is_object());
        assert_eq!(json.status, ExportStatus::Stable);
    }

    #[test]
    fn registering_the_same_id_replaces() {
        let mut r = ExporterRegistry::new();
        assert!(r.list().is_empty());
        r.register(Box::new(JsonExporter));
        r.register(Box::new(JsonExporter));
        assert_eq!(r.list().len(), 1);
    }
}
