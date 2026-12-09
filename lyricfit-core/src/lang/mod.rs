//! 歌詞の言語処理。歌う単位（日本語はモーラ）への分解と、語・アクセント句の取り出し。
//!
//! 整列は `LyricLine` の `units`（歌う単位の列）と、それを束ねる `words` だけを見る。
//! 言語ごとの処理は `LanguageAnalyzer` の実装に閉じ込める。

pub mod ja;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Ja,
}

/// 歌詞の 1 行（1 フレーズ分）を、歌う単位の列に分解する。
pub trait LanguageAnalyzer {
    fn language(&self) -> Language;

    fn analyze(&self, text: &str) -> Result<LyricLine, LangError>;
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
}

/// 歌う単位。日本語ではモーラ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SungUnit {
    /// 発音（カタカナ）
    pub text: String,
    pub kind: UnitKind,
    /// `LyricLine::words` の添字
    pub word: u32,
    /// 母音の無声化が起きるとき false
    pub voiced: bool,
}

/// 語（形態素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    /// 入力上の表層。対応が取れないときは辞書上の表層
    pub surface: String,
    /// 入力上の位置。数字のように表層が変わった語は対応が取れず None
    pub span: Option<CharSpan>,
    /// 表示用の読み（カタカナ、助詞の「は」は「ハ」）
    pub reading: String,
    pub class: WordClass,
    /// 品詞の原文字列（例: `助詞,格助詞,一般,*`）
    pub pos: String,
    /// `LyricLine::units` の範囲。記号の語は空
    pub units: IndexRange,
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
    /// 英字を片仮名読みした
    LatinReadAsKana,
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
    pub language: Language,
    /// 入力そのまま
    pub text: String,
    pub words: Vec<Word>,
    /// 語をまたいだ通し番号で並べた、歌う単位。整列の対象
    pub units: Vec<SungUnit>,
    /// 日本語のみ。英語では空
    pub accent_phrases: Vec<AccentPhrase>,
    pub warnings: Vec<LangWarning>,
}
