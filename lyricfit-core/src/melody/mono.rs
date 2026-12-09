//! 音符列を単旋律に整理する。

use super::options::quarters_to_ticks;
use super::smf::RawNote;
use super::{AnalyzeOptions, ChordRule, MelodyWarning, OverlapRule, WarningCode};

/// 種類ごとに件数をまとめる警告。
#[derive(Debug, Default)]
struct Counter {
    count: u64,
    first_tick: Option<u64>,
}

impl Counter {
    fn hit(&mut self, tick: u64) {
        self.count += 1;
        self.first_tick.get_or_insert(tick);
    }

    fn into_warning(
        self,
        code: WarningCode,
        message: impl FnOnce(u64) -> String,
    ) -> Option<MelodyWarning> {
        (self.count > 0).then(|| MelodyWarning {
            code,
            message: message(self.count),
            tick: self.first_tick,
        })
    }
}

/// `candidate` が `current` より chord の規則で優先されるか。同音高なら優先する。
fn wins(rule: ChordRule, candidate: u8, current: u8) -> bool {
    match rule {
        ChordRule::Highest => candidate >= current,
        ChordRule::Lowest => candidate <= current,
    }
}

/// `notes`（開始 tick、音高の昇順）を、同時に鳴らない 1 本の旋律に整理する。
pub(crate) fn reduce(
    notes: Vec<RawNote>,
    ppq: u16,
    opts: &AnalyzeOptions,
) -> (Vec<RawNote>, Vec<MelodyWarning>) {
    let min_ticks = quarters_to_ticks(opts.min_note_quarters, ppq);
    let tolerance = quarters_to_ticks(opts.monophony.chord_tolerance_quarters, ppq);
    let rule = opts.monophony.chord;

    let mut short = Counter::default();
    let mut poly = Counter::default();
    let mut truncated = Counter::default();
    let mut dropped = Counter::default();

    // 長さ 0 の音符は、設定が 0 でも常に捨てる
    let mut kept = Vec::with_capacity(notes.len());
    for n in notes {
        if n.dur == 0 || n.dur < min_ticks {
            short.hit(n.tick);
        } else {
            kept.push(n);
        }
    }

    // 同時に始まる音符の群から 1 つ選ぶ。群の基準は最初の音符の開始
    let mut chosen: Vec<RawNote> = Vec::with_capacity(kept.len());
    let mut i = 0;
    while let Some(&head) = kept.get(i) {
        let mut best = head;
        let mut j = i + 1;
        while let Some(&n) = kept.get(j) {
            if n.tick.saturating_sub(head.tick) > tolerance {
                break;
            }
            if n.pitch != best.pitch && wins(rule, n.pitch, best.pitch) {
                best = n;
            }
            j += 1;
        }
        if j - i > 1 {
            poly.hit(head.tick);
        }
        chosen.push(best);
        i = j;
    }

    let mut out: Vec<RawNote> = Vec::with_capacity(chosen.len());
    for n in chosen {
        let Some(prev) = out.last_mut() else {
            out.push(n);
            continue;
        };
        if prev.tick.saturating_add(prev.dur) <= n.tick {
            out.push(n);
            continue;
        }
        match opts.monophony.overlap {
            OverlapRule::Truncate => {
                prev.dur = n.tick.saturating_sub(prev.tick);
                truncated.hit(n.tick);
                out.push(n);
            }
            OverlapRule::ByPitch => {
                if wins(rule, n.pitch, prev.pitch) {
                    prev.dur = n.tick.saturating_sub(prev.tick);
                    truncated.hit(n.tick);
                    out.push(n);
                } else {
                    dropped.hit(n.tick);
                }
            }
        }
    }

    let warnings = [
        short.into_warning(WarningCode::ShortNoteDropped, |c| {
            format!("短すぎる音符を {c} 個捨てました")
        }),
        poly.into_warning(WarningCode::PolyphonyReduced, |c| {
            format!("同時に鳴る音を {c} 箇所で 1 音に整理しました")
        }),
        truncated.into_warning(WarningCode::OverlapTruncated, |c| {
            format!("重なっている音符を {c} 個、次の音符の開始で切りました")
        }),
        dropped.into_warning(WarningCode::OverlapNoteDropped, |c| {
            format!("重なっていて優先されなかった音符を {c} 個捨てました")
        }),
    ]
    .into_iter()
    .flatten()
    .collect();

    (out, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPQ: u16 = 480;

    fn n(tick: u64, dur: u64, pitch: u8) -> RawNote {
        RawNote { tick, dur, pitch }
    }

    fn codes(w: &[MelodyWarning]) -> Vec<WarningCode> {
        w.iter().map(|w| w.code).collect()
    }

    #[test]
    fn chord_keeps_the_highest_note_by_default() {
        let (out, w) = reduce(
            vec![n(0, 480, 60), n(0, 480, 64), n(0, 480, 67)],
            PPQ,
            &AnalyzeOptions::default(),
        );
        assert_eq!(out, vec![n(0, 480, 67)]);
        assert_eq!(codes(&w), vec![WarningCode::PolyphonyReduced]);
    }

    #[test]
    fn chord_keeps_the_lowest_note_when_requested() {
        let mut opts = AnalyzeOptions::default();
        opts.monophony.chord = ChordRule::Lowest;
        let (out, _) = reduce(
            vec![n(0, 480, 60), n(0, 480, 64), n(0, 480, 67)],
            PPQ,
            &opts,
        );
        assert_eq!(out, vec![n(0, 480, 60)]);
    }

    #[test]
    fn notes_starting_within_tolerance_count_as_a_chord() {
        // 既定の許容は 128 分音符（15 tick）
        let (out, _) = reduce(
            vec![n(0, 480, 60), n(10, 470, 67)],
            PPQ,
            &AnalyzeOptions::default(),
        );
        assert_eq!(out, vec![n(10, 470, 67)]);
        let (out, _) = reduce(
            vec![n(0, 480, 60), n(100, 380, 67)],
            PPQ,
            &AnalyzeOptions::default(),
        );
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn legato_overlap_is_truncated_at_the_next_onset() {
        let (out, w) = reduce(
            vec![n(0, 600, 60), n(480, 480, 62)],
            PPQ,
            &AnalyzeOptions::default(),
        );
        assert_eq!(out, vec![n(0, 480, 60), n(480, 480, 62)]);
        assert_eq!(codes(&w), vec![WarningCode::OverlapTruncated]);
    }

    #[test]
    fn overlap_rules_differ_for_alternating_voices() {
        // 低い声 60 が長く鳴る間に、高い声 72 と中間の声 64 が始まる
        let input = vec![n(0, 1920, 60), n(480, 960, 72), n(960, 480, 64)];

        let (truncate, _) = reduce(input.clone(), PPQ, &AnalyzeOptions::default());
        assert_eq!(
            truncate,
            vec![n(0, 480, 60), n(480, 480, 72), n(960, 480, 64)]
        );

        let mut opts = AnalyzeOptions::default();
        opts.monophony.overlap = OverlapRule::ByPitch;
        let (by_pitch, w) = reduce(input, PPQ, &opts);
        assert_eq!(by_pitch, vec![n(0, 480, 60), n(480, 960, 72)]);
        assert_eq!(
            codes(&w),
            vec![
                WarningCode::OverlapTruncated,
                WarningCode::OverlapNoteDropped
            ]
        );
    }

    #[test]
    fn short_notes_and_zero_length_notes_are_dropped() {
        // 既定の下限は 64 分音符（30 tick）
        let (out, w) = reduce(
            vec![n(0, 10, 60), n(100, 0, 61), n(200, 480, 62)],
            PPQ,
            &AnalyzeOptions::default(),
        );
        assert_eq!(out, vec![n(200, 480, 62)]);
        assert_eq!(w[0].code, WarningCode::ShortNoteDropped);
        assert!(w[0].message.contains('2'));
        assert_eq!(w[0].tick, Some(0));
    }

    #[test]
    fn warnings_are_aggregated_per_kind() {
        let notes = vec![
            n(0, 960, 60),
            n(240, 960, 62),
            n(480, 960, 64),
            n(720, 960, 65),
        ];
        let (_, w) = reduce(notes, PPQ, &AnalyzeOptions::default());
        assert_eq!(codes(&w), vec![WarningCode::OverlapTruncated]);
        assert!(w[0].message.contains('3'));
    }
}
