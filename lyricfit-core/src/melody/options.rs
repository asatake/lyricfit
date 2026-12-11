//! `analyze_smf` の設定。長さは「4 分音符何個分」で持ち、PPQ で tick に直す。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{BeatStrength, MelodyError};

/// 解析対象トラックの指定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TrackSelector {
    /// トラック番号（0 始まり）
    Index(usize),
    /// トラック名（完全一致）
    Name(String),
}

/// 同時に始まる音符から 1 つ選ぶ規則。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChordRule {
    Highest,
    Lowest,
}

/// 前の音符が鳴っている間に次の音符が始まったときの規則。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverlapRule {
    /// 前の音符を次の開始で切る（レガート向け）
    Truncate,
    /// chord の規則で勝つ方を残す（2 声が混ざったトラック向け）
    ByPitch,
}

/// 単旋律化の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MonophonyOptions {
    pub chord: ChordRule,
    /// 「同時」とみなす開始のずれ（4 分音符単位）
    pub chord_tolerance_quarters: f64,
    pub overlap: OverlapRule,
}

impl Default for MonophonyOptions {
    fn default() -> Self {
        Self {
            chord: ChordRule::Highest,
            chord_tolerance_quarters: 0.03125,
            overlap: OverlapRule::Truncate,
        }
    }
}

/// フレーズ分割の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PhraseOptions {
    /// この長さ以上の休符で区切る（4 分音符単位）
    pub rest_quarters: f64,
    /// 休符で区切ったフレーズがこの小節数を超えたら小節線で分割する
    pub max_bars: u32,
    /// フレーズの中で、この長さ以上の休符を音符のまとまり（`Phrase.groups`）の境目とする（4 分音符単位）。
    /// 拍の吸着幅（`beat_tolerance_quarters`）だけ短い休符も境目とみなす
    pub group_rest_quarters: f64,
}

impl Default for PhraseOptions {
    fn default() -> Self {
        Self {
            rest_quarters: 1.0,
            max_bars: 4,
            group_rest_quarters: 0.25,
        }
    }
}

/// capacity（モーラ数の目安）の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CapacityOptions {
    /// 1 モーラが載る最短の長さ。この 2 倍以上の音符は 2 モーラまで載る（4 分音符単位）
    pub min_mora_quarters: f64,
    /// メリスマ候補とみなす音符の最大長（4 分音符単位）
    pub melisma_max_quarters: f64,
    /// メリスマ候補とみなす、直前の音との最大音程（半音）
    pub melisma_max_interval: u8,
}

impl Default for CapacityOptions {
    fn default() -> Self {
        Self {
            min_mora_quarters: 0.25,
            melisma_max_quarters: 0.5,
            melisma_max_interval: 2,
        }
    }
}

/// 拍子ごとの強弱パターンの上書き。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeterPattern {
    pub num: u8,
    pub den: u16,
    /// `1/den` 単位で `num` 個
    pub pattern: Vec<BeatStrength>,
}

/// `analyze_smf` の設定。すべて省略可能。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AnalyzeOptions {
    /// 省略時は音符数が最多のトラック（同数なら番号が小さい方）
    pub track: Option<TrackSelector>,
    /// 指定時はそのチャンネル（0〜15）の音符だけを使う
    pub channel: Option<u8>,
    pub monophony: MonophonyOptions,
    /// 小節・拍の判定だけで使う吸着幅（4 分音符単位）
    pub beat_tolerance_quarters: f64,
    /// 強拍・中拍の手前この長さ以内で始まり、その拍をまたぐ音符を、食い（syncopated）として扱う（4 分音符単位）
    pub syncopation_max_quarters: f64,
    /// これより短い音符は捨てる（4 分音符単位）
    pub min_note_quarters: f64,
    pub phrase: PhraseOptions,
    /// この長さ以上の音符を `long` とする（4 分音符単位）
    pub long_quarters: f64,
    /// フレーズの最高音からこの半音数以内を `high` とする
    pub high_semitones: u8,
    pub capacity: CapacityOptions,
    pub meter_patterns: Vec<MeterPattern>,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        Self {
            track: None,
            channel: None,
            monophony: MonophonyOptions::default(),
            beat_tolerance_quarters: 0.0625,
            syncopation_max_quarters: 0.5,
            min_note_quarters: 0.0625,
            phrase: PhraseOptions::default(),
            long_quarters: 1.0,
            high_semitones: 2,
            capacity: CapacityOptions::default(),
            meter_patterns: Vec::new(),
        }
    }
}

fn check_positive(name: &str, v: f64) -> Result<(), MelodyError> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(MelodyError::InvalidOption(format!(
            "{name} は 0 より大きい有限の数にしてください（指定値: {v}）"
        )))
    }
}

fn check_non_negative(name: &str, v: f64) -> Result<(), MelodyError> {
    if v.is_finite() && v >= 0.0 {
        Ok(())
    } else {
        Err(MelodyError::InvalidOption(format!(
            "{name} は 0 以上の有限の数にしてください（指定値: {v}）"
        )))
    }
}

impl AnalyzeOptions {
    /// 設定値を検証する。0 除算や無限大を後段に持ち込まないためのもの。
    pub fn validate(&self) -> Result<(), MelodyError> {
        check_non_negative(
            "monophony.chord_tolerance_quarters",
            self.monophony.chord_tolerance_quarters,
        )?;
        check_non_negative("beat_tolerance_quarters", self.beat_tolerance_quarters)?;
        check_positive("syncopation_max_quarters", self.syncopation_max_quarters)?;
        check_non_negative("min_note_quarters", self.min_note_quarters)?;
        check_positive("phrase.rest_quarters", self.phrase.rest_quarters)?;
        check_positive(
            "phrase.group_rest_quarters",
            self.phrase.group_rest_quarters,
        )?;
        check_positive("long_quarters", self.long_quarters)?;
        check_positive(
            "capacity.min_mora_quarters",
            self.capacity.min_mora_quarters,
        )?;
        check_positive(
            "capacity.melisma_max_quarters",
            self.capacity.melisma_max_quarters,
        )?;
        if self.phrase.max_bars == 0 {
            return Err(MelodyError::InvalidOption(
                "phrase.max_bars は 1 以上にしてください".to_string(),
            ));
        }
        if let Some(ch) = self.channel
            && ch > 15
        {
            return Err(MelodyError::InvalidOption(format!(
                "channel は 0〜15 にしてください（指定値: {ch}）"
            )));
        }
        for p in &self.meter_patterns {
            if p.num == 0 || p.den == 0 {
                return Err(MelodyError::InvalidOption(format!(
                    "meter_patterns の拍子 {}/{} が不正です",
                    p.num, p.den
                )));
            }
            if p.pattern.len() != usize::from(p.num) {
                return Err(MelodyError::InvalidOption(format!(
                    "meter_patterns の {}/{} はパターン長が {} 個必要ですが、{} 個指定されています",
                    p.num,
                    p.den,
                    p.num,
                    p.pattern.len()
                )));
            }
        }
        Ok(())
    }
}

/// 4 分音符単位の長さを tick に直す。負数・非有限は 0 になる。
pub(crate) fn quarters_to_ticks(quarters: f64, ppq: u16) -> u64 {
    let v = (quarters * f64::from(ppq)).round();
    if v.is_finite() && v > 0.0 {
        // f64 から u64 への `as` は範囲外を飽和させるので panic しない
        v as u64
    } else {
        0
    }
}
