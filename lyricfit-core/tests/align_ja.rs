//! 日本語の歌詞を合成した旋律に乗せたときの整列と違反を確かめる。旋律はすべてコード上で作る。

#[allow(dead_code)]
mod common;

use common::{SmfBuilder, TrackBuilder};
use lyricfit_core::align::{AlignOptions, CheckResult, LineInput, ViolationCode, check_lyrics};
use lyricfit_core::lang::{Language, LyricsAnalyzer};
use lyricfit_core::melody::{AnalyzeOptions, Melody, analyze_smf};
use midly::Format;

const PPQ: u16 = 480;

/// `(長さ（tick）, 音高)` を隙間なく並べた 4/4 の旋律。
fn melody(notes: &[(u64, u8)]) -> Melody {
    let mut track = TrackBuilder::new().time_sig(0, 4, 2);
    let mut tick = 0;
    for &(dur, pitch) in notes {
        track = track.note(tick, dur, pitch);
        tick += dur;
    }
    let bytes = SmfBuilder::new(Format::SingleTrack, PPQ)
        .track(track.end(tick))
        .build();
    analyze_smf(&bytes, &AnalyzeOptions::default()).expect("解析できること")
}

fn check_with(melody: &Melody, text: &str, opts: &AlignOptions) -> CheckResult {
    let analyzer = LyricsAnalyzer::new().expect("辞書を読み込めること");
    let lines = [LineInput {
        phrase: 0,
        text: text.to_string(),
        language: Language::Ja,
    }];
    check_lyrics(melody, &lines, &analyzer, opts).expect("検証できること")
}

fn check(melody: &Melody, text: &str) -> CheckResult {
    check_with(melody, text, &AlignOptions::default())
}

fn codes(r: &CheckResult) -> Vec<ViolationCode> {
    r.violations.iter().map(|v| v.code).collect()
}

const E: u64 = 240;
const Q: u64 = 480;

fn eighths(pitches: &[u8]) -> Melody {
    let notes: Vec<(u64, u8)> = pitches.iter().map(|&p| (E, p)).collect();
    melody(&notes)
}

#[test]
fn well_fitting_line_has_no_violation() {
    let m = eighths(&[60, 62, 64, 62, 64, 65]);
    let r = check(&m, "飴を渡す");
    assert!(r.violations.is_empty(), "{:?}", r.violations);
    assert_eq!(r.total_cost, 0.0);
    insta::assert_json_snapshot!(r);
}

#[test]
fn particle_on_strong_beat_is_reported() {
    let m = eighths(&[60, 62, 64, 65]);
    let r = check(&m, "を渡す");
    assert_eq!(codes(&r), vec![ViolationCode::ParticleOnStrongBeat]);
    assert_eq!(r.violations[0].note_idx, Some(0));
}

#[test]
fn closed_mora_on_long_note_is_reported() {
    let m = melody(&[(E, 60), (Q, 62), (E, 70)]);
    let r = check(&m, "行った");
    assert!(codes(&r).contains(&ViolationCode::ClosedSyllableOnLongNote));
}

#[test]
fn overflow_without_pack_drops_units() {
    let m = eighths(&[60, 62, 64, 65]);
    let opts = AlignOptions {
        allow_pack: false,
        ..AlignOptions::default()
    };
    let r = check_with(&m, "飴を渡す", &opts);
    assert_eq!(codes(&r), vec![ViolationCode::MoraOverflow]);
    insta::assert_json_snapshot!(r);
}

#[test]
fn overflow_with_pack_reports_pack_used() {
    let m = eighths(&[60, 62, 64, 65]);
    let r = check(&m, "飴を渡す");
    assert!(
        codes(&r)
            .iter()
            .all(|c| *c == ViolationCode::PackUsed || *c == ViolationCode::AccentContourMismatch),
        "{:?}",
        r.violations
    );
    assert!(codes(&r).contains(&ViolationCode::PackUsed));
}

#[test]
fn too_few_units_report_underflow() {
    let m = eighths(&[60, 72, 60, 72, 60, 72]);
    let r = check(&m, "飴");
    assert_eq!(codes(&r), vec![ViolationCode::MoraUnderflow]);
}

#[test]
fn accent_mismatch_on_rising_pitch_after_high_start() {
    let m = eighths(&[60, 64, 64]);
    let r = check(&m, "雨が");
    assert_eq!(codes(&r), vec![ViolationCode::AccentContourMismatch]);
}

#[test]
fn second_phrase_reports_song_wide_note_indices() {
    // フレーズ 0 は 8 分音符 4 つ。2 拍休んで、フレーズ 1 は 2 小節目の頭から 8 分音符 4 つ
    let mut track = TrackBuilder::new().time_sig(0, 4, 2);
    for (k, p) in [60u8, 62, 64, 65].into_iter().enumerate() {
        track = track.note(k as u64 * E, E, p);
    }
    for (k, p) in [60u8, 62, 64, 65].into_iter().enumerate() {
        track = track.note(4 * Q + k as u64 * E, E, p);
    }
    let bytes = SmfBuilder::new(Format::SingleTrack, PPQ)
        .track(track.end(6 * Q))
        .build();
    let m = analyze_smf(&bytes, &AnalyzeOptions::default()).expect("解析できること");
    assert_eq!(m.phrases.len(), 2);

    let analyzer = LyricsAnalyzer::new().expect("辞書を読み込めること");
    let lines = [LineInput {
        phrase: 1,
        text: "を渡す".to_string(),
        language: Language::Ja,
    }];
    let r = check_lyrics(&m, &lines, &analyzer, &AlignOptions::default()).expect("検証できること");

    let line = &r.lines[0];
    assert_eq!(line.phrase, 1);
    let idx: Vec<u32> = line.segments.iter().map(|s| s.note_idx).collect();
    assert_eq!(idx, vec![4, 5, 6, 7]);
    assert_eq!(line.segments[0].tick, 4 * Q);

    assert_eq!(codes(&r), vec![ViolationCode::ParticleOnStrongBeat]);
    let v = &r.violations[0];
    assert_eq!(v.phrase, Some(1));
    assert_eq!(v.note_idx, Some(4));
    assert!(v.message_ja.contains("音符 4"), "{}", v.message_ja);
}
