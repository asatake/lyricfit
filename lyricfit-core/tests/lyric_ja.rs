//! 日本語の歌詞 1 行から `LyricLine` への変換を、JSON のスナップショットで固定する。

use lyricfit_core::lang::LanguageAnalyzer;
use lyricfit_core::lang::ja::JapaneseAnalyzer;

fn analyze(text: &str) -> serde_json::Value {
    let analyzer = JapaneseAnalyzer::new().expect("辞書を読み込めること");
    let line = analyzer.analyze(text).expect("解析できること");
    serde_json::to_value(line).expect("JSON にできること")
}

#[test]
fn particles_and_accent_phrases() {
    insta::assert_json_snapshot!(analyze("橋を渡る"));
}

#[test]
fn youon_sokuon_and_choon() {
    insta::assert_json_snapshot!(analyze("今日は学校へ行った"));
}

#[test]
fn number_and_latin_produce_warnings_and_spans() {
    insta::assert_json_snapshot!(analyze("3時にABCで"));
}
