//! fixtures/public の実曲を、解析、整列、MusicXML の書き出しまで通して確かめる。
//! 期待値は現在の係数での結果の記録で、歌詞が自然に乗ることの保証ではない。

#[allow(dead_code)]
mod common;

use std::fmt::Write as _;
use std::path::Path;

use lyricfit_core::align::{AlignOptions, CheckResult, LineInput, SegmentKind, check_lyrics};
use lyricfit_core::export::{AlignedScore, ExporterRegistry, MemorySink};
use lyricfit_core::lang::{Language, LyricsAnalyzer};
use lyricfit_core::melody::{AnalyzeOptions, Melody, analyze_smf};
use serde_json::Value;

struct Aligned {
    melody: Melody,
    result: CheckResult,
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures/public")
        .join(name)
        .display()
        .to_string()
}

/// 歌詞の行数がフレーズ数の整数倍のとき、同じ数ずつの行を 1 フレーズにまとめる。
fn align(stem: &str, language: Language, expected_phrases: usize) -> Aligned {
    let bytes = std::fs::read(fixture(&format!("{stem}.mid"))).expect("MIDI を読めること");
    let melody = analyze_smf(&bytes, &AnalyzeOptions::default()).expect("解析できること");
    assert_eq!(melody.phrases.len(), expected_phrases);
    let text = std::fs::read_to_string(fixture(&format!("{stem}.txt"))).expect("歌詞を読めること");
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(lines.len() % expected_phrases, 0);
    let inputs: Vec<LineInput> = lines
        .chunks(lines.len() / expected_phrases)
        .zip(&melody.phrases)
        .map(|(chunk, phrase)| LineInput {
            phrase: phrase.id,
            text: chunk.join(" "),
            language,
        })
        .collect();
    let analyzer = LyricsAnalyzer::new().expect("辞書を読み込めること");
    let result = check_lyrics(&melody, &inputs, &analyzer, &AlignOptions::default())
        .expect("検証できること");
    for line in &result.lines {
        assert!(
            line.dropped_units.is_empty(),
            "フレーズ {} で置けなかった単位がある: {:?}",
            line.phrase,
            line.dropped_units
        );
    }
    Aligned { melody, result }
}

/// 読みを音符ごとに並べる。ー は伸ばし、+ は分割の後半、_ は歌わない音符。
fn summary(aligned: &Aligned) -> String {
    let mut out = String::new();
    for line in &aligned.result.lines {
        let readings: Vec<&str> = line
            .segments
            .iter()
            .map(|s| match s.kind {
                SegmentKind::Normal => s.reading.as_str(),
                SegmentKind::Hold => "ー",
                SegmentKind::SplitContinuation => "+",
                SegmentKind::Rest => "_",
            })
            .collect();
        writeln!(out, "phrase {}: {}", line.phrase, readings.join(" "))
            .expect("String への書き込み");
    }
    out.push_str("violations:\n");
    if aligned.result.violations.is_empty() {
        out.push_str("  (none)\n");
    }
    for v in &aligned.result.violations {
        writeln!(
            out,
            "  {:?} {:?} phrase={:?} note={:?} mora={:?}",
            v.code, v.severity, v.phrase, v.note_idx, v.mora_idx
        )
        .expect("String への書き込み");
    }
    out
}

fn musicxml(aligned: &Aligned) -> String {
    let score = AlignedScore::from_check(&aligned.melody, &aligned.result);
    let mut sink = MemorySink::default();
    ExporterRegistry::with_builtin()
        .export("musicxml", &score, &Value::Null, &mut sink)
        .expect("書き出せること");
    String::from_utf8(sink.files.remove(0).1).expect("UTF-8 であること")
}

fn smf_lyrics(aligned: &Aligned) -> String {
    let score = AlignedScore::from_check(&aligned.melody, &aligned.result);
    let mut sink = MemorySink::default();
    ExporterRegistry::with_builtin()
        .export("smf-lyrics", &score, &Value::Null, &mut sink)
        .expect("書き出せること");
    common::dump_smf(&sink.files.remove(0).1)
}

#[test]
fn furusato_alignment_matches_snapshot() {
    let aligned = align("furusato", Language::Ja, 4);
    insta::assert_snapshot!(summary(&aligned));
}

#[test]
fn furusato_musicxml_matches_snapshot() {
    insta::assert_snapshot!(musicxml(&align("furusato", Language::Ja, 4)));
}

#[test]
fn twinkle_alignment_matches_snapshot() {
    let aligned = align("twinkle", Language::En, 3);
    insta::assert_snapshot!(summary(&aligned));
}

#[test]
fn twinkle_musicxml_matches_snapshot() {
    insta::assert_snapshot!(musicxml(&align("twinkle", Language::En, 3)));
}

#[test]
fn furusato_smf_lyrics_matches_snapshot() {
    insta::assert_snapshot!(smf_lyrics(&align("furusato", Language::Ja, 4)));
}

#[test]
fn twinkle_smf_lyrics_matches_snapshot() {
    insta::assert_snapshot!(smf_lyrics(&align("twinkle", Language::En, 3)));
}
