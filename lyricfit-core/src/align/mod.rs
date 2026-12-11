//! 歌詞と旋律の整列と検証。
//!
//! フレーズの音符列と歌詞 1 行の歌う単位列を動的計画法で対応づけ、
//! 無理のある箇所を `Violation` として LLM が直しやすい形で返す。

mod accent;
mod dp;
mod options;
mod required;
#[cfg(test)]
mod testutil;
mod violation;

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::lang::{LangError, Language, LineAnalyzer, LyricLine};
use crate::melody::{Melody, Phrase};

pub use options::{AlignOptions, CostWeights};
pub use required::{RequiredPhrase, check_required_phrases};
pub use violation::{Severity, Violation, ViolationCode};

use dp::{Kind, Path};

/// 整列のエラー。
#[derive(Debug, Error)]
pub enum AlignError {
    #[error("設定値が不正です: {0}")]
    InvalidOption(String),
    #[error("フレーズ {0} が見つかりません")]
    PhraseNotFound(u32),
    #[error("フレーズ {0} の歌詞が複数指定されています")]
    DuplicatePhrase(u32),
    #[error(
        "フレーズ {phrase} は大きすぎて整列できません（音符 {notes} 個 × 歌う単位 {units} 個）。行を短くするか、フレーズを分けてください"
    )]
    PhraseTooLarge {
        phrase: u32,
        notes: usize,
        units: usize,
    },
    #[error(transparent)]
    Lang(#[from] LangError),
}

/// 歌詞 1 行と、それを乗せるフレーズの指定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LineInput {
    /// 乗せるフレーズの `Phrase::id`
    pub phrase: u32,
    pub text: String,
    /// 行の言語。文字種で決まらない文字（空白や記号）はこれに従う。省略時は日本語
    #[serde(default)]
    pub language: Language,
}

/// コストの項目ごとの値。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CostBreakdown {
    pub pack_special: f64,
    pub pack: f64,
    pub split: f64,
    pub melisma: f64,
    pub melisma_forced: f64,
    pub unused_note: f64,
    pub dropped_mora: f64,
    pub particle_on_strong: f64,
    pub special_on_strong: f64,
    pub unstressed_on_strong: f64,
    pub closed_on_long: f64,
    pub accent_mismatch: f64,
}

impl CostBreakdown {
    pub fn add(&mut self, other: &CostBreakdown) {
        self.pack_special += other.pack_special;
        self.pack += other.pack;
        self.split += other.split;
        self.melisma += other.melisma;
        self.melisma_forced += other.melisma_forced;
        self.unused_note += other.unused_note;
        self.dropped_mora += other.dropped_mora;
        self.particle_on_strong += other.particle_on_strong;
        self.special_on_strong += other.special_on_strong;
        self.unstressed_on_strong += other.unstressed_on_strong;
        self.closed_on_long += other.closed_on_long;
        self.accent_mismatch += other.accent_mismatch;
    }

    pub fn total(&self) -> f64 {
        self.pack_special
            + self.pack
            + self.split
            + self.melisma
            + self.melisma_forced
            + self.unused_note
            + self.dropped_mora
            + self.particle_on_strong
            + self.special_on_strong
            + self.unstressed_on_strong
            + self.closed_on_long
            + self.accent_mismatch
    }
}

/// 区切りの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// モーラを置いた音符
    Normal,
    /// 前の区切りのモーラを伸ばす音符
    Hold,
    /// 分割した音符の後半
    SplitContinuation,
    /// モーラを置かない音符
    Rest,
}

/// 歌う区切り。音符 1 つ、または分割した音符の片方。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Segment {
    /// `Note::idx`
    pub note_idx: u32,
    pub tick: u64,
    pub dur: u64,
    pub pitch: u8,
    pub kind: SegmentKind,
    /// 乗せたモーラの行内の番号（pack は 2 つ）
    pub units: Vec<u32>,
    /// 乗せたモーラの発音を連結したもの
    pub reading: String,
    /// 語の最初のモーラを乗せた区切りには、その語の表層。それ以外は空
    pub surface: String,
}

/// 1 行の音符とモーラの対応の内訳。1 音符に 1 モーラでない行を、数え直さずに見分けるための集計。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LineFit {
    /// フレーズの音符数
    pub notes: u32,
    /// 行の歌う単位（モーラ・音節）の数
    pub units: u32,
    /// 前の音を伸ばして歌った音符の数
    pub held: u32,
    /// 1 音符に 2 単位を詰めた音符の数（撥音・促音・長音を含む自然な詰め込みは数えない）
    pub packed: u32,
    /// 1 音符を 2 つに割って 2 単位を乗せた音符の数
    pub split: u32,
    /// 歌わずに休んだ音符の数
    pub unused: u32,
    /// 音符が足りず乗らなかった単位の数
    pub dropped: u32,
}

/// 1 行の結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LineResult {
    pub phrase: u32,
    pub analysis: LyricLine,
    pub segments: Vec<Segment>,
    /// 音符が足りず、乗らなかったモーラの番号
    pub dropped_units: Vec<u32>,
    pub fit: LineFit,
    pub cost: f64,
    pub cost_breakdown: CostBreakdown,
}

/// 検証の結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResult {
    pub lines: Vec<LineResult>,
    pub violations: Vec<Violation>,
    pub total_cost: f64,
    pub cost_breakdown: CostBreakdown,
}

/// 歌詞を旋律に整列し、違反を返す。
pub fn check_lyrics(
    melody: &Melody,
    lines: &[LineInput],
    analyzer: &dyn LineAnalyzer,
    opts: &AlignOptions,
) -> Result<CheckResult, AlignError> {
    opts.validate()?;

    let mut seen = HashSet::new();
    let mut targets = Vec::with_capacity(lines.len());
    for input in lines {
        if !seen.insert(input.phrase) {
            return Err(AlignError::DuplicatePhrase(input.phrase));
        }
        let phrase = melody
            .phrases
            .iter()
            .find(|p| p.id == input.phrase)
            .ok_or(AlignError::PhraseNotFound(input.phrase))?;
        targets.push((input, phrase));
    }

    let mut result = CheckResult {
        lines: Vec::with_capacity(lines.len()),
        violations: Vec::new(),
        total_cost: 0.0,
        cost_breakdown: CostBreakdown::default(),
    };
    for (input, phrase) in targets {
        let analysis = analyzer.analyze_line(&input.text, input.language)?;
        let (notes, units) = (phrase.notes.len(), analysis.units.len());
        if !dp::fits(notes, units) {
            return Err(AlignError::PhraseTooLarge {
                phrase: phrase.id,
                notes,
                units,
            });
        }
        let path = dp::align(phrase, &analysis, opts);
        result
            .violations
            .extend(violation::collect(phrase, &analysis, &path));
        let line = build_line(phrase, analysis, &path);
        result.cost_breakdown.add(&line.cost_breakdown);
        result.lines.push(line);
    }
    result.total_cost = result.cost_breakdown.total();
    Ok(result)
}

fn build_line(phrase: &Phrase, analysis: LyricLine, path: &Path) -> LineResult {
    let mut segments = Vec::new();
    let mut dropped_units = Vec::new();
    let mut fit = LineFit {
        notes: u32::try_from(phrase.notes.len()).unwrap_or(u32::MAX),
        units: u32::try_from(analysis.units.len()).unwrap_or(u32::MAX),
        ..LineFit::default()
    };
    for step in &path.steps {
        match step.kind {
            Kind::Hold => fit.held += 1,
            Kind::Pack => fit.packed += 1,
            Kind::Split => fit.split += 1,
            Kind::Rest => fit.unused += 1,
            Kind::Drop => fit.dropped += 1,
            Kind::Sing | Kind::PackSpecial => {}
        }
        if step.kind == Kind::Drop {
            dropped_units.push(step.unit as u32);
            continue;
        }
        let Some(note) = phrase.notes.get(step.note) else {
            continue;
        };
        let make = |kind, tick, dur, units: Vec<u32>| {
            let reading = units
                .iter()
                .filter_map(|&u| analysis.units.get(u as usize))
                .map(|u| u.text.as_str())
                .collect();
            let surface = surface_of(&analysis, &units);
            Segment {
                note_idx: note.idx,
                tick,
                dur,
                pitch: note.pitch,
                kind,
                units,
                reading,
                surface,
            }
        };
        let first = step.unit as u32;
        match step.kind {
            Kind::Sing => {
                segments.push(make(SegmentKind::Normal, note.tick, note.dur, vec![first]))
            }
            Kind::PackSpecial | Kind::Pack => segments.push(make(
                SegmentKind::Normal,
                note.tick,
                note.dur,
                vec![first, first + 1],
            )),
            Kind::Split => {
                let half = note.dur / 2;
                segments.push(make(SegmentKind::Normal, note.tick, half, vec![first]));
                segments.push(make(
                    SegmentKind::SplitContinuation,
                    note.tick + half,
                    note.dur - half,
                    vec![first + 1],
                ));
            }
            Kind::Hold => segments.push(make(SegmentKind::Hold, note.tick, note.dur, vec![])),
            Kind::Rest => segments.push(make(SegmentKind::Rest, note.tick, note.dur, vec![])),
            Kind::Drop => {}
        }
    }
    LineResult {
        phrase: phrase.id,
        analysis,
        segments,
        dropped_units,
        fit,
        cost: path.cost.total(),
        cost_breakdown: path.cost.clone(),
    }
}

fn surface_of(line: &LyricLine, units: &[u32]) -> String {
    line.words
        .iter()
        .filter(|w| w.units.start < w.units.end && units.contains(&w.units.start))
        .map(|w| w.surface.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::testutil::{english_line, line_of, note, phrase_of, plain_line};
    use crate::lang::Stress::{Primary, Unstressed};
    use crate::lang::UnitKind::Normal;
    use crate::lang::WordClass::Content;
    use crate::lang::{Language, LyricLine};
    use crate::melody::BeatStrength::{Medium, Strong, Weak};

    /// 解析済みの行をそのまま返す、テスト用の `LineAnalyzer`。
    struct Fixed(LyricLine);

    impl LineAnalyzer for Fixed {
        fn analyze_line(&self, _text: &str, _language: Language) -> Result<LyricLine, LangError> {
            Ok(self.0.clone())
        }
    }

    fn melody_of(phrase: Phrase) -> Melody {
        Melody {
            ppq: 480,
            track: crate::melody::TrackInfo {
                index: 0,
                name: None,
            },
            tempo: vec![],
            time_signatures: vec![],
            phrases: vec![phrase],
            warnings: vec![],
        }
    }

    fn input() -> Vec<LineInput> {
        vec![LineInput {
            phrase: 0,
            text: "x".to_string(),
            language: Language::Ja,
        }]
    }

    fn check(phrase: Phrase, line: LyricLine, opts: &AlignOptions) -> CheckResult {
        check_lyrics(&melody_of(phrase), &input(), &Fixed(line), opts).expect("検証できること")
    }

    #[test]
    fn oversized_phrase_is_rejected_before_aligning() {
        let notes = (0..2000).map(|i| note(i, Weak, 60)).collect();
        let texts = vec!["ア"; 2000];
        let err = check_lyrics(
            &melody_of(phrase_of(notes)),
            &input(),
            &Fixed(plain_line(&texts)),
            &AlignOptions::default(),
        )
        .expect_err("大きすぎるフレーズは拒否すること");
        assert!(matches!(
            err,
            AlignError::PhraseTooLarge {
                phrase: 0,
                notes: 2000,
                units: 2000
            }
        ));
    }

    fn codes(r: &CheckResult) -> Vec<ViolationCode> {
        r.violations.iter().map(|v| v.code).collect()
    }

    #[test]
    fn four_units_on_twelve_quarter_notes_report_underflow() {
        let beats = [Strong, Weak, Medium, Weak];
        let notes = (0..12)
            .map(|i| note(i, beats[i as usize % 4], 60))
            .collect();
        let r = check(
            phrase_of(notes),
            plain_line(&["ア", "イ", "ウ", "エ"]),
            &AlignOptions::default(),
        );
        assert!(codes(&r).contains(&ViolationCode::MoraUnderflow));
    }

    #[test]
    fn equal_counts_have_no_violation_and_zero_cost() {
        let notes = (0..3).map(|i| note(i, Weak, 60)).collect();
        let r = check(
            phrase_of(notes),
            plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        assert!(r.violations.is_empty());
        assert_eq!(r.total_cost, 0.0);
        assert_eq!(r.lines[0].segments.len(), 3);
    }

    #[test]
    fn pack_reports_info_and_overflow_when_disallowed() {
        let mk = || {
            let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
            notes[0].two_mora = true;
            phrase_of(notes)
        };
        let line = plain_line(&["ア", "イ", "ウ"]);
        let r = check(mk(), line.clone(), &AlignOptions::default());
        assert_eq!(codes(&r), vec![ViolationCode::PackUsed]);
        assert_eq!(r.lines[0].segments[0].reading, "アイ");

        let strict = AlignOptions {
            allow_pack: false,
            ..AlignOptions::default()
        };
        let r = check(mk(), line, &strict);
        assert_eq!(codes(&r), vec![ViolationCode::MoraOverflow]);
        assert_eq!(r.lines[0].dropped_units.len(), 1);
    }

    fn fit_of(r: &CheckResult) -> LineFit {
        r.lines[0].fit.clone()
    }

    #[test]
    fn exact_fit_has_only_notes_and_units() {
        let notes: Vec<_> = (0..3).map(|i| note(i, Weak, 60)).collect();
        let r = check(
            phrase_of(notes),
            plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        let fit = LineFit {
            notes: 3,
            units: 3,
            ..LineFit::default()
        };
        assert_eq!(fit_of(&r), fit);
    }

    #[test]
    fn hold_is_counted_in_fit() {
        let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        notes[1].melisma_candidate = true;
        let r = check(
            phrase_of(notes),
            plain_line(&["ア"]),
            &AlignOptions::default(),
        );
        let fit = LineFit {
            notes: 2,
            units: 1,
            held: 1,
            ..LineFit::default()
        };
        assert_eq!(fit_of(&r), fit);
    }

    #[test]
    fn pack_is_counted_in_fit() {
        let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        notes[0].two_mora = true;
        let r = check(
            phrase_of(notes),
            plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        let fit = LineFit {
            notes: 2,
            units: 3,
            packed: 1,
            ..LineFit::default()
        };
        assert_eq!(fit_of(&r), fit);
    }

    #[test]
    fn special_mora_pack_is_not_counted_as_packed() {
        use crate::lang::UnitKind::Hatsuon;
        let line = line_of(
            &[("缶", Content, &[("カ", Normal), ("ン", Hatsuon)][..])],
            &[(0, 1, 0)],
        );
        let mut notes = vec![note(0, Weak, 60)];
        notes[0].two_mora = true;
        let r = check(phrase_of(notes), line, &AlignOptions::default());
        let fit = LineFit {
            notes: 1,
            units: 2,
            ..LineFit::default()
        };
        assert_eq!(fit_of(&r), fit);
    }

    #[test]
    fn split_is_counted_in_fit() {
        let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        notes[0].two_mora = true;
        let opts = AlignOptions {
            allow_pack: false,
            allow_split: true,
            ..AlignOptions::default()
        };
        let r = check(phrase_of(notes), plain_line(&["ア", "イ", "ウ"]), &opts);
        let fit = LineFit {
            notes: 2,
            units: 3,
            split: 1,
            ..LineFit::default()
        };
        assert_eq!(fit_of(&r), fit);
    }

    #[test]
    fn overflow_is_counted_as_dropped() {
        let notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        let r = check(
            phrase_of(notes),
            plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        assert_eq!(fit_of(&r).dropped as usize, r.lines[0].dropped_units.len());
        assert_eq!(fit_of(&r).dropped, 1);
    }

    #[test]
    fn underflow_counts_match_segments() {
        let notes: Vec<_> = (0..3).map(|i| note(i, Weak, 60)).collect();
        let r = check(
            phrase_of(notes),
            plain_line(&["ア"]),
            &AlignOptions::default(),
        );
        let count = |k| r.lines[0].segments.iter().filter(|s| s.kind == k).count() as u32;
        let fit = fit_of(&r);
        assert_eq!(fit.held, count(SegmentKind::Hold));
        assert_eq!(fit.unused, count(SegmentKind::Rest));
        assert_eq!(fit.held + fit.unused, 2);
    }

    #[test]
    fn split_makes_two_segments_with_halved_duration() {
        let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        notes[0].two_mora = true;
        notes[0].dur = 961;
        let opts = AlignOptions {
            allow_pack: false,
            allow_split: true,
            ..AlignOptions::default()
        };
        let r = check(phrase_of(notes), plain_line(&["ア", "イ", "ウ"]), &opts);
        let s = &r.lines[0].segments;
        assert_eq!(s.len(), 3);
        assert_eq!(
            (s[0].kind, s[0].tick, s[0].dur),
            (SegmentKind::Normal, 0, 480)
        );
        assert_eq!(
            (s[1].kind, s[1].tick, s[1].dur),
            (SegmentKind::SplitContinuation, 480, 481)
        );
        assert_eq!(codes(&r), vec![ViolationCode::SplitUsed]);
    }

    #[test]
    fn special_mora_pack_is_silent_even_without_allow_pack() {
        use crate::lang::UnitKind::Hatsuon;
        let line = line_of(
            &[("缶", Content, &[("カ", Normal), ("ン", Hatsuon)][..])],
            &[],
        );
        let opts = AlignOptions {
            allow_pack: false,
            ..AlignOptions::default()
        };
        let r = check(phrase_of(vec![note(0, Weak, 60)]), line, &opts);
        assert!(r.violations.is_empty());
        assert_eq!(r.lines[0].segments[0].surface, "缶");
    }

    #[test]
    fn particle_violation_only_on_strong_beat() {
        use crate::lang::WordClass::Particle;
        let line = || line_of(&[("は", Particle, &[("ハ", Normal)][..])], &[]);
        let strong = check(
            phrase_of(vec![note(0, Strong, 60)]),
            line(),
            &AlignOptions::default(),
        );
        assert_eq!(codes(&strong), vec![ViolationCode::ParticleOnStrongBeat]);
        let medium = check(
            phrase_of(vec![note(0, Medium, 60)]),
            line(),
            &AlignOptions::default(),
        );
        assert!(medium.violations.is_empty());
        assert!(medium.total_cost > 0.0);
    }

    fn happy_line() -> LyricLine {
        english_line(&[(
            "happy",
            &[("hap", Primary), ("py", Unstressed)][..],
            &[][..],
        )])
    }

    #[test]
    fn english_stress_mismatch_names_the_stressed_syllable() {
        let notes = vec![note(0, Weak, 60), note(1, Strong, 60)];
        let r = check(phrase_of(notes), happy_line(), &AlignOptions::default());
        assert_eq!(codes(&r), vec![ViolationCode::EnglishStressMismatch]);
        let v = &r.violations[0];
        assert_eq!(v.severity, Severity::Warn);
        assert_eq!(v.mora_idx, Some(1));
        assert_eq!(
            v.message_ja,
            "フレーズ 0: 「happy」の強勢のない音節「py」が強拍（音符 1）に乗っています。強勢のある音節（hap）を強拍に置くか、語を入れ替えてください。"
        );
        assert!(r.cost_breakdown.unstressed_on_strong > 0.0);
    }

    #[test]
    fn english_stress_on_medium_costs_but_is_not_reported() {
        let notes = vec![note(0, Weak, 60), note(1, Medium, 60)];
        let r = check(phrase_of(notes), happy_line(), &AlignOptions::default());
        assert!(r.violations.is_empty());
        assert_eq!(r.total_cost, 0.75);
    }

    #[test]
    fn syllable_noun_is_used_in_messages_for_english_lines() {
        let notes = vec![note(0, Weak, 60)];
        let r = check(phrase_of(notes), happy_line(), &AlignOptions::default());
        let overflow = r
            .violations
            .iter()
            .find(|v| v.code == ViolationCode::MoraOverflow)
            .expect("溢れが報告されること");
        assert!(overflow.message_ja.contains("音節が 1 個乗りません"));
        assert!(!overflow.message_ja.contains("モーラ"));

        let notes: Vec<_> = (0..4).map(|i| note(i, Weak, 60)).collect();
        let r = check(phrase_of(notes), happy_line(), &AlignOptions::default());
        let under = r
            .violations
            .iter()
            .find(|v| v.code == ViolationCode::MoraUnderflow)
            .expect("不足が報告されること");
        assert!(under.message_ja.contains("音節が足りません"));
        assert!(under.message_ja.contains("音節をあと"));
    }

    #[test]
    fn mixed_lines_use_the_combined_noun() {
        let mut line = plain_line(&["ア", "イ"]);
        let en = happy_line();
        line.units.extend(en.units.into_iter().map(|mut u| {
            u.word = 1;
            u
        }));
        let r = check(
            phrase_of(vec![note(0, Weak, 60)]),
            line,
            &AlignOptions::default(),
        );
        let overflow = r
            .violations
            .iter()
            .find(|v| v.code == ViolationCode::MoraOverflow)
            .expect("溢れが報告されること");
        assert!(overflow.message_ja.contains("モーラ（音節）"));
    }

    #[test]
    fn variant_hints_follow_the_direction_of_the_miss() {
        let every = english_line(&[(
            "every",
            &[("e", Primary), ("ve", Unstressed), ("ry", Unstressed)][..],
            &[2][..],
        )]);
        let few = vec![note(0, Weak, 60), note(1, Weak, 60)];
        let opts = AlignOptions {
            allow_pack: false,
            ..AlignOptions::default()
        };
        let r = check(phrase_of(few), every.clone(), &opts);
        let overflow = &r.violations[0];
        assert_eq!(overflow.code, ViolationCode::MoraOverflow);
        assert!(
            overflow
                .message_ja
                .ends_with("「every」は 2 音節でも歌えます。")
        );

        // 音符が多いときは、少ない音節数の案内は出さない
        let many: Vec<_> = (0..5).map(|i| note(i, Weak, 60)).collect();
        let r = check(phrase_of(many), every, &opts);
        let under = r
            .violations
            .iter()
            .find(|v| v.code == ViolationCode::MoraUnderflow)
            .expect("不足が報告されること");
        assert!(!under.message_ja.contains("音節でも歌えます"));
    }

    #[test]
    fn underflow_suggests_a_longer_alternative_reading() {
        let word = english_line(&[("fire", &[("fi", Primary), ("re", Unstressed)][..], &[3][..])]);
        let notes: Vec<_> = (0..4).map(|i| note(i, Weak, 60)).collect();
        let r = check(phrase_of(notes), word, &AlignOptions::default());
        let under = r
            .violations
            .iter()
            .find(|v| v.code == ViolationCode::MoraUnderflow)
            .expect("不足が報告されること");
        assert!(
            under
                .message_ja
                .ends_with("「fire」は 3 音節でも歌えます。"),
            "{}",
            under.message_ja
        );
    }

    #[test]
    fn closed_mora_on_long_note_is_reported() {
        use crate::lang::UnitKind::Sokuon;
        let line = line_of(&[("ッ", Content, &[("ッ", Sokuon)][..])], &[]);
        let mut n = note(0, Weak, 60);
        n.long = true;
        let r = check(phrase_of(vec![n]), line, &AlignOptions::default());
        assert_eq!(codes(&r), vec![ViolationCode::ClosedSyllableOnLongNote]);
    }

    #[test]
    fn accent_mismatch_is_reported_as_info() {
        let line = line_of(
            &[("雨", Content, &[("ア", Normal), ("メ", Normal)][..])],
            &[(0, 1, 1)],
        );
        let notes = vec![note(0, Weak, 60), note(1, Weak, 64)];
        let r = check(phrase_of(notes), line, &AlignOptions::default());
        assert_eq!(codes(&r), vec![ViolationCode::AccentContourMismatch]);
        assert_eq!(r.violations[0].severity, Severity::Info);
    }

    #[test]
    fn hold_on_melisma_candidate_has_no_violation() {
        let mut notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        notes[1].melisma_candidate = true;
        let r = check(
            phrase_of(notes),
            plain_line(&["ア"]),
            &AlignOptions::default(),
        );
        assert!(r.violations.is_empty());
        assert_eq!(r.lines[0].segments[1].kind, SegmentKind::Hold);
        assert_eq!(r.total_cost, 0.5);
    }

    #[test]
    fn forced_hold_is_reported_even_with_zero_weight() {
        let notes: Vec<_> = (0..2).map(|i| note(i, Weak, 60)).collect();
        let mut opts = AlignOptions::default();
        opts.costs.melisma_forced = 0.0;
        let r = check(phrase_of(notes), plain_line(&["ア"]), &opts);
        assert_eq!(r.lines[0].segments[1].kind, SegmentKind::Hold);
        assert_eq!(codes(&r), vec![ViolationCode::MoraUnderflow]);
        assert_eq!(r.violations[0].severity, Severity::Warn);
        assert_eq!(r.violations[0].note_idx, Some(1));
    }

    #[test]
    fn empty_note_and_unit_lists_do_not_panic() {
        let opts = AlignOptions::default();
        let r = check(phrase_of(vec![]), plain_line(&[]), &opts);
        assert!(r.violations.is_empty());
        let r = check(phrase_of(vec![]), plain_line(&["ア"]), &opts);
        assert_eq!(codes(&r), vec![ViolationCode::MoraOverflow]);
        let r = check(phrase_of(vec![note(0, Weak, 60)]), plain_line(&[]), &opts);
        assert_eq!(codes(&r), vec![ViolationCode::MoraUnderflow]);
        assert_eq!(r.violations[0].severity, Severity::Error);
    }

    #[test]
    fn total_cost_equals_breakdown_total_and_is_deterministic() {
        let notes: Vec<_> = (0..6).map(|i| note(i, Strong, 60 + i as u8)).collect();
        let line = plain_line(&["ア", "イ"]);
        let a = check(
            phrase_of(notes.clone()),
            line.clone(),
            &AlignOptions::default(),
        );
        let b = check(phrase_of(notes), line, &AlignOptions::default());
        assert_eq!(a, b);
        assert_eq!(a.total_cost, a.cost_breakdown.total());
        assert_eq!(a.lines[0].cost, a.lines[0].cost_breakdown.total());
    }

    #[test]
    fn unknown_or_duplicate_phrase_is_an_error() {
        let m = melody_of(phrase_of(vec![note(0, Weak, 60)]));
        let fixed = Fixed(plain_line(&["ア"]));
        let opts = AlignOptions::default();
        let bad = [LineInput {
            phrase: 9,
            text: String::new(),
            language: Language::Ja,
        }];
        assert!(matches!(
            check_lyrics(&m, &bad, &fixed, &opts),
            Err(AlignError::PhraseNotFound(9))
        ));
        let dup = [input(), input()].concat();
        assert!(matches!(
            check_lyrics(&m, &dup, &fixed, &opts),
            Err(AlignError::DuplicatePhrase(0))
        ));
    }

    #[test]
    fn invalid_options_are_rejected_first() {
        let m = melody_of(phrase_of(vec![]));
        let mut opts = AlignOptions::default();
        opts.costs.split = f64::NAN;
        let r = check_lyrics(&m, &[], &Fixed(plain_line(&[])), &opts);
        assert!(matches!(r, Err(AlignError::InvalidOption(_))));
    }
}
