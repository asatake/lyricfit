//! 合成した旋律から、整列、AlignedScore、全形式の書き出しまでを通して確かめる。

#[allow(dead_code)]
mod common;

use common::{SmfBuilder, TrackBuilder};
use lyricfit_core::align::{AlignOptions, LineInput, SegmentKind, check_lyrics};
use lyricfit_core::export::{AlignedScore, ExporterRegistry, MemorySink};
use lyricfit_core::lang::{Language, LyricsAnalyzer};
use lyricfit_core::melody::{AnalyzeOptions, Melody, analyze_smf};
use midly::Format;
use serde_json::Value;

const PPQ: u16 = 480;
const E: u64 = 240;
const Q: u64 = 480;

/// フレーズ 0（8 分音符 6 つ）、休符、フレーズ 1（4 分音符 4 つ）、休符、フレーズ 2（4 分音符 2 つ）。
fn melody() -> Melody {
    let mut track = TrackBuilder::new().time_sig(0, 4, 2);
    let mut tick = 0;
    for p in [60, 62, 64, 62, 64, 65] {
        track = track.note(tick, E, p);
        tick += E;
    }
    tick += 2 * Q;
    for p in [60, 60, 67, 67] {
        track = track.note(tick, Q, p);
        tick += Q;
    }
    tick += 2 * Q;
    for p in [69, 69] {
        track = track.note(tick, Q, p);
        tick += Q;
    }
    let bytes = SmfBuilder::new(Format::SingleTrack, PPQ)
        .track(track.end(tick))
        .build();
    analyze_smf(&bytes, &AnalyzeOptions::default()).expect("解析できること")
}

fn score() -> AlignedScore {
    let melody = melody();
    assert_eq!(melody.phrases.len(), 3, "フレーズが 3 つに分かれること");
    let analyzer = LyricsAnalyzer::new().expect("辞書を読み込めること");
    let lines = [
        LineInput {
            phrase: 0,
            text: "飴を渡す".to_string(),
            language: Language::Ja,
        },
        LineInput {
            phrase: 1,
            text: "Twinkle twinkle".to_string(),
            language: Language::En,
        },
    ];
    let result =
        check_lyrics(&melody, &lines, &analyzer, &AlignOptions::default()).expect("検証できること");
    AlignedScore::from_check(&melody, &result)
}

#[test]
fn score_covers_every_note_and_leaves_unlined_phrase_empty() {
    let s = score();
    assert_eq!(s.notes.len(), 12);
    assert_eq!(s.ppq, PPQ);
    assert_eq!(s.language, Language::Ja);
    assert!(
        s.notes
            .iter()
            .filter(|n| n.phrase == 2)
            .all(|n| n.lyric.is_none())
    );
    assert!(
        s.notes
            .iter()
            .filter(|n| n.phrase != 2)
            .all(|n| n.lyric.is_some())
    );
    assert!(s.notes.windows(2).all(|w| w[0].tick <= w[1].tick));
}

#[test]
fn language_is_per_note() {
    let s = score();
    let en: Vec<_> = s
        .notes
        .iter()
        .filter(|n| n.phrase == 1)
        .filter_map(|n| n.lyric.as_ref())
        .filter(|l| l.kind == SegmentKind::Normal)
        .map(|l| l.lang)
        .collect();
    assert!(!en.is_empty());
    assert!(en.iter().all(|&l| l == Language::En));
}

fn export(id: &str, opts: &Value) -> String {
    let mut sink = MemorySink::default();
    let report = ExporterRegistry::with_builtin()
        .export(id, &score(), opts, &mut sink)
        .expect("書き出せること");
    assert_eq!(report.files.len(), 1);
    assert_eq!(sink.files.len(), 1);
    String::from_utf8(sink.files.remove(0).1).expect("UTF-8 であること")
}

#[test]
fn json_export_matches_snapshot() {
    insta::assert_snapshot!(export("json", &Value::Null));
}

#[test]
fn csv_export_matches_snapshot() {
    insta::assert_snapshot!(export("csv", &Value::Null));
}

#[test]
fn text_export_matches_snapshot() {
    insta::assert_snapshot!(export("text", &Value::Null));
}

#[test]
fn musicxml_export_matches_snapshot() {
    insta::assert_snapshot!(export("musicxml", &Value::Null));
}

#[test]
fn smf_lyrics_export_matches_snapshot() {
    let mut sink = MemorySink::default();
    ExporterRegistry::with_builtin()
        .export("smf-lyrics", &score(), &Value::Null, &mut sink)
        .expect("書き出せること");
    assert_eq!(sink.files.len(), 1);
    assert_eq!(sink.files[0].0, "mid");
    insta::assert_snapshot!(common::dump_smf(&sink.files[0].1));
}

#[test]
fn json_export_round_trips() {
    let back: AlignedScore =
        serde_json::from_str(&export("json", &Value::Null)).expect("読み戻せること");
    assert_eq!(back, score());
}
