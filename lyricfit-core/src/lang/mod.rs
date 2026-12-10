//! 歌詞の言語処理。歌う単位（日本語はモーラ）への分解と、語・アクセント句の取り出し。
//!
//! 整列は `LyricLine` の `units`（歌う単位の列）と、それを束ねる `words` だけを見る。
//! 言語ごとの処理は `LanguageAnalyzer` の実装に閉じ込め、行全体の解析は `LineAnalyzer` が受け持つ。

pub mod en;
pub mod ja;
mod mixed;

pub use mixed::LyricsAnalyzer;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 言語処理のエラー。
#[derive(Debug, Error)]
pub enum LangError {
    #[error("辞書を読み込めませんでした: {0}")]
    DictionaryLoad(String),
    #[error("歌詞を解析できませんでした: {0}")]
    Analyze(String),
}

/// 対応言語。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Ja,
    En,
}

/// 1 つの言語だけで書かれた歌詞を、歌う単位の列に分解する。
pub trait LanguageAnalyzer {
    fn language(&self) -> Language;

    fn analyze(&self, text: &str) -> Result<LyricLine, LangError>;
}

/// 歌詞の 1 行（1 フレーズ分）を、行の言語を指定して分解する。日英混在の行も扱う。
pub trait LineAnalyzer {
    /// `language` は行の言語。文字種から言語が決まらない文字（空白や記号）はこれに従う。
    fn analyze_line(&self, text: &str, language: Language) -> Result<LyricLine, LangError>;
}

/// 入力上の文字位置の範囲 `[start, end)`。char 単位（UTF-8 のバイト位置ではない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CharSpan {
    pub start: u32,
    pub end: u32,
}

/// 配列の添字の範囲 `[start, end)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexRange {
    pub start: u32,
    pub end: u32,
}

/// 語の分類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WordClass {
    Content,
    Particle,
    AuxVerb,
    Symbol,
}

/// 歌う単位の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Normal,
    /// 拗音（キャ、シュ、ショ）
    Youon,
    /// 外来語の小書き母音を伴う音（ファ、ティ、ウォ）
    SmallVowel,
    /// 促音（ッ）
    Sokuon,
    /// 撥音（ン）
    Hatsuon,
    /// 長音（ー）
    Choon,
    /// 英語の音節
    Syllable,
}

/// 英語の強勢。CMUdict の母音の数字（1 / 2 / 0）に対応する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stress {
    Primary,
    Secondary,
    Unstressed,
}

/// 歌う単位。日本語ではモーラ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SungUnit {
    /// 日本語は発音（カタカナ）。英語は綴りを音節ごとに区切った断片
    pub text: String,
    pub kind: UnitKind,
    /// `LyricLine::words` の添字
    pub word: u32,
    /// 母音の無声化が起きるとき false
    pub voiced: bool,
    /// 英語の強勢。日本語と、辞書にない英単語では None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stress: Option<Stress>,
    /// この音節の音素（ARPAbet、例: `["HH", "AE1"]`）。日本語と、辞書にない英単語では空
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phonemes: Vec<String>,
}

/// 語（形態素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    /// 入力上の表層。対応が取れないときは辞書上の表層
    pub surface: String,
    /// 入力上の位置。数字のように表層が変わった語は対応が取れず None
    pub span: Option<CharSpan>,
    /// 表示用の読み。日本語はカタカナ（助詞の「は」は「ハ」）、英語は綴りの音節区切り（`hap-py`）
    pub reading: String,
    pub class: WordClass,
    /// 品詞の原文字列（例: `助詞,格助詞,一般,*`）
    pub pos: String,
    /// `LyricLine::units` の範囲。記号の語は空
    pub units: IndexRange,
    pub lang: Language,
    /// 英語で、辞書の最初の発音以外の読みでの音節数（重複なし、昇順）。歌い方の選択肢として示す
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alt_unit_counts: Vec<u32>,
}

/// アクセント句。日本語のみ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccentPhrase {
    /// `LyricLine::words` の範囲
    pub words: IndexRange,
    /// 東京式アクセントの型。0 は平板、n は n モーラ目の直後で下がる
    pub accent: u8,
}

/// 警告の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LangWarningCode {
    /// 辞書にない語で、モーラ数が数えられない
    UnknownWord,
    /// 数字を読みに変換した
    NumberReading,
    /// 英単語が辞書になく、音節数を推定した
    EstimatedSyllables,
}

/// 解析中に見つかった、結果に影響する事象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LangWarning {
    pub code: LangWarningCode,
    pub message: String,
    pub span: Option<CharSpan>,
}

/// 歌詞 1 行の解析結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LyricLine {
    /// 行の言語（解析時に指定されたもの）
    pub language: Language,
    /// 入力そのまま
    pub text: String,
    pub words: Vec<Word>,
    /// 語をまたいだ通し番号で並べた、歌う単位。整列の対象
    pub units: Vec<SungUnit>,
    /// 日本語の語だけが対象。英語の語は入らない
    pub accent_phrases: Vec<AccentPhrase>,
    pub warnings: Vec<LangWarning>,
}
