//! 整列結果を、出力形式に依存しない形にまとめた中間表現。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::align::{CheckResult, LineResult, Segment, SegmentKind, ViolationCode};
use crate::lang::Language;
use crate::melody::{Melody, Note, TempoChange, TimeSignatureChange};

/// 語内での位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Syllabic {
    /// 語を 1 音符で歌う
    Single,
    /// 語の最初
    Begin,
    /// 語の途中
    Middle,
    /// 語の最後
    End,
}

impl Syllabic {
    pub fn as_str(self) -> &'static str {
        match self {
            Syllabic::Single => "single",
            Syllabic::Begin => "begin",
            Syllabic::Middle => "middle",
            Syllabic::End => "end",
        }
    }
}

/// 音符に乗った歌詞。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteLyric {
    /// 語の最初の単位が乗る音符だけが持つ表記。それ以外は空
    pub surface: String,
    pub reading: String,
    pub kind: SegmentKind,
    /// `kind` が `normal` または `split_continuation` のときだけ
    pub syllabic: Option<Syllabic>,
    pub lang: Language,
}

/// 音符 1 つ（分割した音符は 2 つ）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlignedNote {
    /// `Phrase::id`
    pub phrase: u32,
    /// `Note::idx`。分割した音符は同じ値が 2 つ並ぶ
    pub idx: u32,
    pub bar: u32,
    pub tick: u64,
    pub dur: u64,
    pub pitch: u8,
    /// 歌詞の行が無いフレーズの音符は `None`
    pub lyric: Option<NoteLyric>,
}

/// 警告の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScoreWarningCode {
    /// 詰め込みで 1 音符に 2 つ乗せた
    RhythmChangedByPack,
    /// 音符を 2 つに分割した
    RhythmChangedBySplit,
    /// 音符が足りず乗らなかった単位がある
    DroppedUnits,
    /// 出力形式が表せない情報を省いた
    FormatOmitsInfo,
}

/// 形式に依らず利用者に伝えるべき警告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScoreWarning {
    pub code: ScoreWarningCode,
    /// 曲全体についての警告（`FORMAT_OMITS_INFO`）では `None`
    pub phrase: Option<u32>,
    pub note_idx: Option<u32>,
    pub message: String,
}

/// 整列結果。出力形式（`Exporter`）はこれだけを入力とする。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AlignedScore {
    /// 最初の行の言語。混在がありうるため、正は各音符の `lyric.lang`
    pub language: Language,
    pub ppq: u16,
    pub tempo: Vec<TempoChange>,
    pub time_signatures: Vec<TimeSignatureChange>,
    pub notes: Vec<AlignedNote>,
    pub warnings: Vec<ScoreWarning>,
}

impl AlignedScore {
    /// 旋律と検証結果から作る。旋律の全フレーズの音符を並べ、行の無いフレーズは歌詞なしにする。
    pub fn from_check(melody: &Melody, result: &CheckResult) -> AlignedScore {
        let mut notes = Vec::new();
        for phrase in &melody.phrases {
            let line = result.lines.iter().find(|l| l.phrase == phrase.id);
            for note in &phrase.notes {
                push_note(&mut notes, phrase.id, note, line);
            }
        }
        AlignedScore {
            language: result
                .lines
                .first()
                .map_or(Language::Ja, |l| l.analysis.language),
            ppq: melody.ppq,
            tempo: melody.tempo.clone(),
            time_signatures: melody.time_signatures.clone(),
            notes,
            warnings: warnings_of(result),
        }
    }
}

fn push_note(out: &mut Vec<AlignedNote>, phrase: u32, note: &Note, line: Option<&LineResult>) {
    let segments: Vec<&Segment> = line
        .map(|l| {
            l.segments
                .iter()
                .filter(|s| s.note_idx == note.idx)
                .collect()
        })
        .unwrap_or_default();
    match line {
        Some(line) if !segments.is_empty() => {
            for seg in segments {
                out.push(AlignedNote {
                    phrase,
                    idx: note.idx,
                    bar: note.bar,
                    tick: seg.tick,
                    dur: seg.dur,
                    pitch: seg.pitch,
                    lyric: Some(lyric_of(line, seg)),
                });
            }
        }
        _ => out.push(AlignedNote {
            phrase,
            idx: note.idx,
            bar: note.bar,
            tick: note.tick,
            dur: note.dur,
            pitch: note.pitch,
            lyric: None,
        }),
    }
}

fn lyric_of(line: &LineResult, seg: &Segment) -> NoteLyric {
    let analysis = &line.analysis;
    let unit_at = |i: u32| analysis.units.get(i as usize);
    let word_of = |i: u32| unit_at(i).and_then(|u| analysis.words.get(u.word as usize));
    let lang = seg
        .units
        .first()
        .and_then(|&i| word_of(i))
        .map_or(analysis.language, |w| w.lang);
    let syllabic = match (seg.kind, seg.units.first(), seg.units.last()) {
        (SegmentKind::Normal | SegmentKind::SplitContinuation, Some(&first), Some(&last)) => {
            let starts = word_of(first).is_none_or(|w| w.units.start == first);
            let ends = word_of(last).is_none_or(|w| w.units.end == last + 1);
            Some(match (starts, ends) {
                (true, true) => Syllabic::Single,
                (true, false) => Syllabic::Begin,
                (false, true) => Syllabic::End,
                (false, false) => Syllabic::Middle,
            })
        }
        _ => None,
    };
    NoteLyric {
        surface: seg.surface.clone(),
        reading: seg.reading.clone(),
        kind: seg.kind,
        syllabic,
        lang,
    }
}

fn warnings_of(result: &CheckResult) -> Vec<ScoreWarning> {
    let mut out = Vec::new();
    for v in &result.violations {
        let code = match v.code {
            ViolationCode::PackUsed => ScoreWarningCode::RhythmChangedByPack,
            ViolationCode::SplitUsed => ScoreWarningCode::RhythmChangedBySplit,
            _ => continue,
        };
        let Some(phrase) = v.phrase else { continue };
        out.push(ScoreWarning {
            code,
            phrase: Some(phrase),
            note_idx: v.note_idx,
            message: v.message_ja.clone(),
        });
    }
    for line in &result.lines {
        if line.dropped_units.is_empty() {
            continue;
        }
        let texts: Vec<&str> = line
            .dropped_units
            .iter()
            .filter_map(|&i| line.analysis.units.get(i as usize))
            .map(|u| u.text.as_str())
            .collect();
        out.push(ScoreWarning {
            code: ScoreWarningCode::DroppedUnits,
            phrase: Some(line.phrase),
            note_idx: None,
            message: format!(
                "フレーズ {}: 音符が足りず「{}」が書き出しに含まれていません。",
                line.phrase,
                texts.join("」「")
            ),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::{CostBreakdown, LineFit, Severity, Violation};
    use crate::lang::{IndexRange, LyricLine, SungUnit, UnitKind, Word, WordClass};
    use crate::melody::{BeatStrength, Capacity, Phrase, TrackInfo};

    fn note(idx: u32, tick: u64) -> Note {
        Note {
            idx,
            tick,
            dur: 480,
            pitch: 60,
            bar: 1,
            beat: BeatStrength::Weak,
            syncopated: false,
            long: false,
            high: false,
            melisma_candidate: false,
            two_mora: false,
        }
    }

    fn phrase(id: u32, n: u32) -> Phrase {
        let notes: Vec<Note> = (0..n).map(|i| note(i, u64::from(i) * 480)).collect();
        Phrase {
            id,
            bar: 1,
            start_tick: 0,
            end_tick: u64::from(n) * 480,
            notes,
            groups: vec![n],
            capacity: Capacity {
                min: n,
                typical: n,
                max: n,
            },
        }
    }

    fn melody(phrases: Vec<Phrase>) -> Melody {
        Melody {
            ppq: 480,
            track: TrackInfo {
                index: 0,
                name: None,
            },
            tempo: vec![],
            time_signatures: vec![],
            phrases,
            warnings: vec![],
        }
    }

    /// 語ごとの単位数から、語と単位を作る。
    fn analysis(words: &[(&str, &[&str])]) -> LyricLine {
        let mut out_words = Vec::new();
        let mut units = Vec::new();
        for (wi, (surface, us)) in words.iter().enumerate() {
            let start = units.len() as u32;
            for t in *us {
                units.push(SungUnit {
                    text: (*t).to_string(),
                    kind: UnitKind::Syllable,
                    word: wi as u32,
                    voiced: true,
                    stress: None,
                    phonemes: vec![],
                });
            }
            out_words.push(Word {
                surface: (*surface).to_string(),
                span: None,
                reading: String::new(),
                class: WordClass::Content,
                pos: String::new(),
                units: IndexRange {
                    start,
                    end: units.len() as u32,
                },
                lang: Language::En,
                alt_unit_counts: vec![],
            });
        }
        LyricLine {
            language: Language::En,
            text: String::new(),
            words: out_words,
            units,
            accent_phrases: vec![],
            warnings: vec![],
        }
    }

    fn seg(
        note_idx: u32,
        kind: SegmentKind,
        units: &[u32],
        reading: &str,
        surface: &str,
    ) -> Segment {
        Segment {
            note_idx,
            tick: u64::from(note_idx) * 480,
            dur: 480,
            pitch: 60,
            kind,
            units: units.to_vec(),
            reading: reading.to_string(),
            surface: surface.to_string(),
        }
    }

    fn result(lines: Vec<LineResult>, violations: Vec<Violation>) -> CheckResult {
        CheckResult {
            lines,
            violations,
            total_cost: 0.0,
            cost_breakdown: CostBreakdown::default(),
        }
    }

    fn line_result(phrase: u32, analysis: LyricLine, segments: Vec<Segment>) -> LineResult {
        LineResult {
            phrase,
            analysis,
            segments,
            dropped_units: vec![],
            fit: LineFit::default(),
            cost: 0.0,
            cost_breakdown: CostBreakdown::default(),
        }
    }

    #[test]
    fn syllabic_covers_single_begin_middle_end() {
        // "a" (1 音節) + "bcde" (3 音節)
        let line = analysis(&[("a", &["a"]), ("bcde", &["b", "c", "d"])]);
        let segs = vec![
            seg(0, SegmentKind::Normal, &[0], "a", "a"),
            seg(1, SegmentKind::Normal, &[1], "b", "bcde"),
            seg(2, SegmentKind::Normal, &[2], "c", ""),
            seg(3, SegmentKind::Normal, &[3], "d", ""),
        ];
        let m = melody(vec![phrase(0, 4)]);
        let s = AlignedScore::from_check(&m, &result(vec![line_result(0, line, segs)], vec![]));
        let got: Vec<_> = s
            .notes
            .iter()
            .map(|n| n.lyric.as_ref().and_then(|l| l.syllabic))
            .collect();
        assert_eq!(
            got,
            vec![
                Some(Syllabic::Single),
                Some(Syllabic::Begin),
                Some(Syllabic::Middle),
                Some(Syllabic::End)
            ]
        );
        assert_eq!(s.language, Language::En);
    }

    #[test]
    fn pack_takes_start_of_first_and_end_of_last_unit() {
        let line = analysis(&[("ab", &["a", "b"])]);
        let segs = vec![seg(0, SegmentKind::Normal, &[0, 1], "ab", "ab")];
        let m = melody(vec![phrase(0, 1)]);
        let s = AlignedScore::from_check(&m, &result(vec![line_result(0, line, segs)], vec![]));
        assert_eq!(
            s.notes[0].lyric.as_ref().and_then(|l| l.syllabic),
            Some(Syllabic::Single)
        );
    }

    #[test]
    fn hold_and_rest_have_no_syllabic() {
        let line = analysis(&[("ab", &["a", "b"])]);
        let segs = vec![
            seg(0, SegmentKind::Normal, &[0], "a", "ab"),
            seg(0, SegmentKind::SplitContinuation, &[1], "b", ""),
            seg(1, SegmentKind::Hold, &[], "", ""),
            seg(2, SegmentKind::Rest, &[], "", ""),
        ];
        let m = melody(vec![phrase(0, 3)]);
        let s = AlignedScore::from_check(&m, &result(vec![line_result(0, line, segs)], vec![]));
        assert_eq!(s.notes.len(), 4);
        assert_eq!(s.notes[0].idx, s.notes[1].idx);
        let syllabics: Vec<_> = s
            .notes
            .iter()
            .map(|n| n.lyric.as_ref().and_then(|l| l.syllabic))
            .collect();
        assert_eq!(
            syllabics,
            vec![Some(Syllabic::Begin), Some(Syllabic::End), None, None]
        );
        let kinds: Vec<_> = s
            .notes
            .iter()
            .filter_map(|n| n.lyric.as_ref().map(|l| l.kind))
            .collect();
        assert_eq!(
            kinds,
            vec![
                SegmentKind::Normal,
                SegmentKind::SplitContinuation,
                SegmentKind::Hold,
                SegmentKind::Rest
            ]
        );
    }

    #[test]
    fn split_continuation_takes_syllabic_from_its_units() {
        let line = analysis(&[("abc", &["a", "b", "c"])]);
        let segs = vec![
            seg(0, SegmentKind::Normal, &[0], "a", "abc"),
            seg(0, SegmentKind::SplitContinuation, &[1], "b", ""),
            seg(1, SegmentKind::Normal, &[2], "c", ""),
        ];
        let m = melody(vec![phrase(0, 2)]);
        let s = AlignedScore::from_check(&m, &result(vec![line_result(0, line, segs)], vec![]));
        let got: Vec<_> = s
            .notes
            .iter()
            .map(|n| n.lyric.as_ref().and_then(|l| l.syllabic))
            .collect();
        assert_eq!(
            got,
            vec![
                Some(Syllabic::Begin),
                Some(Syllabic::Middle),
                Some(Syllabic::End)
            ]
        );
    }

    #[test]
    fn phrase_without_line_has_no_lyric() {
        let line = analysis(&[("a", &["a"])]);
        let segs = vec![seg(0, SegmentKind::Normal, &[0], "a", "a")];
        let m = melody(vec![phrase(0, 1), phrase(1, 2)]);
        let s = AlignedScore::from_check(&m, &result(vec![line_result(0, line, segs)], vec![]));
        assert_eq!(s.notes.len(), 3);
        assert!(s.notes[0].lyric.is_some());
        assert!(s.notes[1..].iter().all(|n| n.lyric.is_none()));
        assert_eq!(s.notes[2].phrase, 1);
    }

    #[test]
    fn no_lines_defaults_to_japanese() {
        let m = melody(vec![phrase(0, 1)]);
        let s = AlignedScore::from_check(&m, &result(vec![], vec![]));
        assert_eq!(s.language, Language::Ja);
    }

    #[test]
    fn warnings_come_from_pack_split_and_dropped_units() {
        let line = analysis(&[("ab", &["a", "b"])]);
        let mut lr = line_result(0, line, vec![]);
        lr.dropped_units = vec![1];
        let violation = |code, note_idx| Violation {
            code,
            severity: Severity::Info,
            phrase: Some(0),
            note_idx,
            mora_idx: None,
            message_ja: "m".to_string(),
        };
        let r = result(
            vec![lr],
            vec![
                violation(ViolationCode::PackUsed, Some(2)),
                violation(ViolationCode::SplitUsed, Some(3)),
                violation(ViolationCode::MoraOverflow, None),
            ],
        );
        let s = AlignedScore::from_check(&melody(vec![phrase(0, 1)]), &r);
        let codes: Vec<_> = s.warnings.iter().map(|w| w.code).collect();
        assert_eq!(
            codes,
            vec![
                ScoreWarningCode::RhythmChangedByPack,
                ScoreWarningCode::RhythmChangedBySplit,
                ScoreWarningCode::DroppedUnits
            ]
        );
        assert_eq!(s.warnings[0].note_idx, Some(2));
        assert!(s.warnings[2].message.contains("「b」"));
    }
}
