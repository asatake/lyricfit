//! SMF からボーカルメロディを取り出し、フレーズ・強拍・capacity を求める。

mod meter;
mod mono;
mod options;
mod phrase;
mod smf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub(crate) use meter::{BarSpan, MeterMap};
pub use options::{
    AnalyzeOptions, CapacityOptions, ChordRule, MeterPattern, MonophonyOptions, OverlapRule,
    PhraseOptions, TrackSelector,
};

/// メロディ解析のエラー。
#[derive(Debug, Error)]
pub enum MelodyError {
    #[error("SMF の解析に失敗しました: {0}")]
    Parse(String),
    #[error("SMPTE タイムコード形式の SMF には対応していません")]
    UnsupportedTiming,
    #[error("format 2（Sequential）の SMF には対応していません")]
    UnsupportedFormat,
    #[error("PPQ が 0 の SMF は扱えません")]
    InvalidPpq,
    #[error("指定されたトラックが見つかりません: {0}")]
    TrackNotFound(String),
    #[error("トラック {0} に音符がありません")]
    TrackHasNoNotes(usize),
    #[error("解析対象の音符が見つかりません")]
    NoNotes,
    #[error("設定値が不正です: {0}")]
    InvalidOption(String),
}

/// 解析元のトラック。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrackInfo {
    /// トラック番号（0 始まり）
    pub index: usize,
    pub name: Option<String>,
}

/// テンポ変更。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TempoChange {
    pub tick: u64,
    pub bpm: f64,
}

/// 拍子変更。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimeSignatureChange {
    pub tick: u64,
    pub num: u8,
    pub den: u16,
}

/// 警告の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningCode {
    MultipleNoteTracks,
    UnclosedNote,
    ShortNoteDropped,
    PolyphonyReduced,
    OverlapTruncated,
    OverlapNoteDropped,
    InvalidTimeSignature,
    InvalidTempo,
}

/// 解析中に見つかった、結果に影響する事象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MelodyWarning {
    pub code: WarningCode,
    pub message: String,
    /// 最初に見つかった位置
    pub tick: Option<u64>,
}

/// 拍の強さ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BeatStrength {
    Strong,
    Medium,
    Weak,
}

/// フレーズに入るモーラ数の目安。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capacity {
    /// 音符の結合（メリスマ）を最大に使った場合
    pub min: u32,
    /// 音符数
    pub typical: u32,
    /// 短い音符への詰め込みを最大に使った場合
    pub max: u32,
}

/// 単旋律化した後の音符。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    /// 曲全体での通し番号（0 始まり）
    pub idx: u32,
    pub tick: u64,
    pub dur: u64,
    pub pitch: u8,
    /// 小節番号（1 始まり）
    pub bar: u32,
    /// 拍の強さ。食い（`syncopated`）のときは、またいだ先の拍の強さ
    pub beat: BeatStrength,
    /// 弱い位置で始まり、直後の強拍・中拍をまたいで鳴り続ける音符（食い）。
    /// 歌詞の強勢は、始まりの位置ではなくまたいだ拍に置くのが自然なため、`beat` を引き上げる
    pub syncopated: bool,
    pub long: bool,
    pub high: bool,
    /// 前の音を伸ばして歌っても自然な音符（フレーズの先頭以外で、強拍でなく、短く、直前との音程が小さい）。
    /// `capacity.min` と整列のメリスマのコストが、同じ判定を使う
    pub melisma_candidate: bool,
    /// 2 モーラまで載せられる長さ（最小のモーラ長の 2 倍以上）。
    /// `capacity.max` と整列の詰め込み・分割の条件が、同じ判定を使う
    pub two_mora: bool,
}

/// 休符や小節線で区切った歌唱単位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Phrase {
    pub id: u32,
    /// 開始小節（1 始まり）
    pub bar: u32,
    pub start_tick: u64,
    pub end_tick: u64,
    pub notes: Vec<Note>,
    /// 休符で区切った音符のまとまりごとの音符数（例: `[2, 2, 5, 3, 5]`）。合計は `notes.len()` と一致する。
    /// 区切りは `phrase.group_rest_quarters` 以上の休符。歌詞の語をまとまりごとに置く目安になる
    #[serde(default)]
    pub groups: Vec<u32>,
    pub capacity: Capacity,
}

/// SMF のボーカルメロディの解析結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Melody {
    pub ppq: u16,
    pub track: TrackInfo,
    pub tempo: Vec<TempoChange>,
    pub time_signatures: Vec<TimeSignatureChange>,
    pub phrases: Vec<Phrase>,
    pub warnings: Vec<MelodyWarning>,
}

/// SMF のバイト列からボーカルメロディを解析する。
///
/// ファイルの読み込みは呼び出し側が行う。
pub fn analyze_smf(data: &[u8], opts: &AnalyzeOptions) -> Result<Melody, MelodyError> {
    opts.validate()?;
    let smf = smf::read_smf(data, opts)?;
    let (notes, mono_warnings) = mono::reduce(smf.notes, smf.ppq, opts);
    if notes.is_empty() {
        return Err(MelodyError::NoNotes);
    }

    let meter = meter::MeterMap::new(
        &smf.time_signatures,
        smf.ppq,
        options::quarters_to_ticks(opts.beat_tolerance_quarters, smf.ppq),
        options::quarters_to_ticks(opts.syncopation_max_quarters, smf.ppq),
        &opts.meter_patterns,
    );
    let phrases = phrase::build_phrases(&notes, &meter, smf.ppq, opts);

    let mut warnings = smf.warnings;
    warnings.extend(mono_warnings);
    Ok(Melody {
        ppq: smf.ppq,
        track: smf.track,
        tempo: smf.tempo,
        time_signatures: smf.time_signatures,
        phrases,
        warnings,
    })
}
