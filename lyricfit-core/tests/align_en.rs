//! 英語の歌詞を合成した旋律に乗せたときの整列と違反を確かめる。旋律はすべてコード上で作る。
//!
//! 題材は「きらきら星」の原曲（Twinkle, Twinkle, Little Star。歌詞は Jane Taylor、1806 年）。著作権は切れている。

#[allow(dead_code)]
mod common;

use common::{SmfBuilder, TrackBuilder};
use lyricfit_core::align::{AlignOptions, CheckResult, LineInput, ViolationCode, check_lyrics};
use lyricfit_core::lang::{Language, LyricsAnalyzer, UnitKind};
use lyricfit_core::melody::{AnalyzeOptions, Melody, analyze_smf};
use midly::Format;

const PPQ: u16 = 480;
const Q: u64 = 480;
const H: u64 = 960;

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

/// C C G G A A G（最後は 2 分音符）。
fn twinkle() -> Melody {
    melody(&[
        (Q, 60),
        (Q, 60),
        (Q, 67),
        (Q, 67),
        (Q, 69),
        (Q, 69),
        (H, 67),
    ])
}

fn check_with(melody: &Melody, text: &str, language: Language, opts: &AlignOptions) -> CheckResult {
    let analyzer = LyricsAnalyzer::new().expect("辞書を読み込めること");
    let lines = [LineInput {
        phrase: 0,
        text: text.to_string(),
        language,
    }];
    check_lyrics(melody, &lines, &analyzer, opts).expect("検証できること")
}

fn check(melody: &Melody, text: &str) -> CheckResult {
    check_with(melody, text, Language::En, &AlignOptions::default())
}

fn codes(r: &CheckResult) -> Vec<ViolationCode> {
    r.violations.iter().map(|v| v.code).collect()
}

#[test]
fn twinkle_twinkle_fits_without_violations() {
    let m = twinkle();
    assert_eq!(m.phrases.len(), 1);
    let r = check(&m, "Twinkle, twinkle, little star");
    assert!(r.violations.is_empty(), "{:?}", r.violations);
    assert_eq!(r.total_cost, 0.0);
    let line = &r.lines[0];
    assert_eq!(line.analysis.language, Language::En);
    assert_eq!(line.analysis.units.len(), 7);
    assert!(
        line.analysis
            .units
            .iter()
            .all(|u| u.kind == UnitKind::Syllable)
    );
    insta::assert_json_snapshot!(r);
}

#[test]
fn extra_leading_word_overflows_on_the_seven_note_melody() {
    let m = twinkle();
    let opts = AlignOptions {
        allow_pack: false,
        ..AlignOptions::default()
    };
    let r = check_with(&m, "A twinkle twinkle little star", Language::En, &opts);
    assert_eq!(codes(&r), vec![ViolationCode::MoraOverflow]);
    insta::assert_json_snapshot!(r);
}

#[test]
fn extra_leading_word_shifts_the_stress_off_the_downbeat() {
    // 8 音符に 8 音節。「A」を足すと、2 つ目の「twinkle」の「kle」が 2 小節目の頭に来る
    let m = melody(&[
        (Q, 60),
        (Q, 60),
        (Q, 67),
        (Q, 67),
        (Q, 69),
        (Q, 69),
        (Q, 67),
        (Q, 67),
    ]);
    let r = check(&m, "A twinkle twinkle little star");
    assert_eq!(codes(&r), vec![ViolationCode::EnglishStressMismatch]);
    let v = &r.violations[0];
    assert!(v.message_ja.contains("「twinkle」"), "{}", v.message_ja);
    assert!(v.message_ja.contains("「kle」"), "{}", v.message_ja);
    assert!(v.message_ja.contains("（twin）"), "{}", v.message_ja);
    insta::assert_json_snapshot!(r);
}

#[test]
fn unstressed_syllable_on_the_downbeat_is_reported() {
    // 「little」の「tle」が 2 小節目の頭に来る
    let m = melody(&[(Q, 60), (Q, 60), (Q, 67), (Q, 67), (Q, 69), (Q, 69)]);
    let r = check(&m, "Star twinkle little star");
    assert_eq!(codes(&r), vec![ViolationCode::EnglishStressMismatch]);
    let v = &r.violations[0];
    assert!(v.message_ja.contains("「little」"), "{}", v.message_ja);
    assert!(v.message_ja.contains("「tle」"), "{}", v.message_ja);
    assert!(v.message_ja.contains("（lit）"), "{}", v.message_ja);
}

#[test]
fn every_on_too_few_notes_suggests_the_two_syllable_reading() {
    let m = melody(&[(Q, 60), (Q, 62)]);
    let opts = AlignOptions {
        allow_pack: false,
        ..AlignOptions::default()
    };
    let r = check_with(&m, "every", Language::En, &opts);
    let overflow = r
        .violations
        .iter()
        .find(|v| v.code == ViolationCode::MoraOverflow)
        .expect("溢れが報告されること");
    assert!(
        overflow
            .message_ja
            .contains("「every」は 2 音節でも歌えます。"),
        "{}",
        overflow.message_ja
    );
    assert!(overflow.message_ja.contains("音節"));
    assert!(!overflow.message_ja.contains("モーラ"));
}

#[test]
fn fire_on_too_many_notes_does_not_suggest_a_two_syllable_reading() {
    let m = melody(&[(Q, 60), (Q, 62), (Q, 64)]);
    let r = check(&m, "fire");
    let under = r
        .violations
        .iter()
        .find(|v| v.code == ViolationCode::MoraUnderflow)
        .expect("不足が報告されること");
    assert!(!under.message_ja.contains("でも歌えます"));
}

#[test]
fn unknown_english_word_is_estimated_and_reported() {
    let m = melody(&[(Q, 60), (Q, 62)]);
    let r = check(&m, "Zorblax");
    assert_eq!(codes(&r), vec![ViolationCode::EstimatedSyllables]);
    assert!(r.violations[0].message_ja.contains("音節数を 2 と推定"));
}

#[test]
fn english_word_in_a_japanese_line_is_aligned_as_a_syllable() {
    // 君(2) の(1) Heart(1) に(1) 火(1) を(1) つけて(3) の 10 単位に、8 分音符 11 個
    let m = melody(&[
        (Q / 2, 60),
        (Q / 2, 62),
        (Q / 2, 64),
        (Q / 2, 65),
        (Q / 2, 67),
        (Q / 2, 65),
        (Q / 2, 64),
        (Q / 2, 62),
        (Q / 2, 60),
        (Q / 2, 62),
        (Q / 2, 64),
    ]);
    let r = check_with(
        &m,
        "君のHeartに火をつけて",
        Language::Ja,
        &AlignOptions::default(),
    );
    let line = &r.lines[0];
    assert_eq!(line.analysis.language, Language::Ja);
    let heart = line
        .analysis
        .words
        .iter()
        .find(|w| w.surface == "Heart")
        .expect("Heart が語になること");
    assert_eq!(heart.lang, Language::En);
    let kinds: Vec<UnitKind> = (heart.units.start..heart.units.end)
        .filter_map(|i| line.analysis.units.get(i as usize))
        .map(|u| u.kind)
        .collect();
    assert_eq!(kinds, [UnitKind::Syllable]);
    assert!(
        line.segments
            .iter()
            .any(|s| s.surface == "Heart" && s.reading == "Heart")
    );
    insta::assert_json_snapshot!(r);
}
