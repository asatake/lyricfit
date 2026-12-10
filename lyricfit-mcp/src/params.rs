//! ツールの入出力の型。doc コメントは JSON Schema の description として公開される。

use lyricfit_core::align::{AlignOptions, LineInput, RequiredPhrase};
use lyricfit_core::export::{ExporterInfo, ScoreWarning};
use lyricfit_core::melody::{AnalyzeOptions, Melody};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 旋律の入力元。`midi_path` と `melody` のどちらか 1 つだけを指定する。
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct MelodySource {
    /// 解析する標準 MIDI ファイル（SMF）のパス。相対パスはサーバーの作業ディレクトリ基準
    #[serde(default)]
    pub midi_path: Option<String>,
    /// analyze_melody の出力をそのまま渡した旋律。`midi_path` とは同時に指定しない
    #[serde(default)]
    pub melody: Option<Melody>,
    /// `midi_path` を解析するときの設定。`melody` と同時に指定するとエラー
    #[serde(default)]
    pub analyze_options: Option<AnalyzeOptions>,
}

/// analyze_melody の入力。
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AnalyzeParams {
    /// 解析する標準 MIDI ファイル（SMF）のパス。相対パスはサーバーの作業ディレクトリ基準
    pub midi_path: String,
    /// 解析設定。省略した項目は既定値
    #[serde(default)]
    pub options: Option<AnalyzeOptions>,
}

/// check_lyrics の入力。
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CheckParams {
    #[serde(flatten)]
    pub source: MelodySource,
    /// 歌詞の行。`phrase` は analyze_melody が返したフレーズの id
    pub lines: Vec<LineInput>,
    /// 歌詞のどこかに入れたい言葉。見つからなければ違反として返る
    #[serde(default)]
    pub must_include: Vec<RequiredPhrase>,
    /// 整列の設定とコスト係数。省略した項目は既定値
    #[serde(default)]
    pub options: Option<AlignOptions>,
}

/// list_export_formats の入力（なし）。
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListFormatsParams {}

/// list_export_formats の出力。
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListFormatsOutput {
    /// 使える書き出し形式。`id` を export_alignment の `format` に渡す
    pub formats: Vec<ExporterInfo>,
}

/// export_alignment の入力。check_lyrics と同じ整列をして、結果をファイルに書く。
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExportParams {
    #[serde(flatten)]
    pub source: MelodySource,
    /// 歌詞の行。`phrase` は analyze_melody が返したフレーズの id
    pub lines: Vec<LineInput>,
    /// 整列の設定とコスト係数。省略した項目は既定値
    #[serde(default)]
    pub options: Option<AlignOptions>,
    /// 書き出し形式の id（list_export_formats で確認する）
    pub format: String,
    /// 形式ごとのオプション。list_export_formats の `options` のスキーマに従う
    #[serde(default)]
    pub format_options: Option<serde_json::Value>,
    /// 出力先のディレクトリ。無ければ作る
    pub output_dir: String,
    /// 出力ファイル名の拡張子を除いた部分。省略時は「lyricfit」
    #[serde(default)]
    pub file_stem: Option<String>,
    /// 同名のファイルがあるとき上書きするか。既定は false（あるとエラー）
    #[serde(default)]
    pub overwrite: bool,
}

/// export_alignment の出力。
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// 書き出したファイルのパス
    pub files: Vec<String>,
    /// 整列で歌詞のリズムが変わった箇所など、形式に関わらない注意点
    pub warnings: Vec<ScoreWarning>,
}
