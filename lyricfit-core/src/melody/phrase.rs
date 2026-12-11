//! 単旋律の音符列をフレーズに区切り、long・high・capacity を求める。

use super::meter::{BeatInfo, MeterMap};
use super::options::quarters_to_ticks;
use super::smf::RawNote;
use super::{AnalyzeOptions, BeatStrength, Capacity, Note, Phrase};

type Positioned = (RawNote, BeatInfo);

/// `notes`（重なりの無い単旋律、開始 tick の昇順）をフレーズに分ける。
pub(crate) fn build_phrases(
    notes: &[RawNote],
    meter: &MeterMap,
    ppq: u16,
    opts: &AnalyzeOptions,
) -> Vec<Phrase> {
    let rest_ticks = quarters_to_ticks(opts.phrase.rest_quarters, ppq);

    let mut groups: Vec<Vec<Positioned>> = Vec::new();
    let mut group_start_bar: u32 = 0;
    for &n in notes {
        let info = meter.locate(n.tick, n.tick.saturating_add(n.dur));
        let starts_new = match groups.last().and_then(|g| g.last()) {
            None => true,
            Some((prev, _)) => {
                let gap = n.tick.saturating_sub(prev.tick.saturating_add(prev.dur));
                // 食いで音符の bar が動くことはないので、小節の分割は常に開始位置の小節で判定する
                gap >= rest_ticks
                    || u64::from(info.bar)
                        >= u64::from(group_start_bar) + u64::from(opts.phrase.max_bars)
            }
        };
        if starts_new {
            group_start_bar = info.bar;
            groups.push(Vec::new());
        }
        if let Some(g) = groups.last_mut() {
            g.push((n, info));
        }
    }

    let mut next_idx: u32 = 0;
    let mut phrases = Vec::with_capacity(groups.len());
    for (id, group) in groups.iter().enumerate() {
        let phrase = make_phrase(id, group, ppq, opts, next_idx);
        next_idx = next_idx.saturating_add(phrase.capacity.typical);
        phrases.push(phrase);
    }
    phrases
}

fn make_phrase(
    id: usize,
    group: &[Positioned],
    ppq: u16,
    opts: &AnalyzeOptions,
    first_idx: u32,
) -> Phrase {
    let long_ticks = quarters_to_ticks(opts.long_quarters, ppq);
    let melisma_ticks = quarters_to_ticks(opts.capacity.melisma_max_quarters, ppq);
    let mora_ticks = quarters_to_ticks(opts.capacity.min_mora_quarters, ppq).max(1);

    let max_pitch = group.iter().map(|(n, _)| n.pitch).max().unwrap_or(0);
    let min_pitch = group.iter().map(|(n, _)| n.pitch).min().unwrap_or(0);
    let high_enabled = max_pitch - min_pitch > opts.high_semitones;

    let mut notes = Vec::with_capacity(group.len());
    let mut max_capacity: u64 = 0;
    let mut melisma_candidates: u32 = 0;
    let mut prev_pitch: Option<u8> = None;
    for (offset, (n, info)) in group.iter().enumerate() {
        let idx = u32::try_from(offset)
            .unwrap_or(u32::MAX)
            .saturating_add(first_idx);

        let two_mora = n.dur / mora_ticks >= 2;
        let melisma_candidate = prev_pitch.is_some_and(|prev| {
            info.beat != BeatStrength::Strong
                && n.dur <= melisma_ticks
                && n.pitch.abs_diff(prev) <= opts.capacity.melisma_max_interval
        });
        max_capacity += if two_mora { 2 } else { 1 };
        if melisma_candidate {
            melisma_candidates += 1;
        }
        prev_pitch = Some(n.pitch);

        notes.push(Note {
            idx,
            tick: n.tick,
            dur: n.dur,
            pitch: n.pitch,
            bar: info.bar,
            beat: info.beat,
            syncopated: info.syncopated,
            long: n.dur >= long_ticks,
            high: high_enabled && max_pitch - n.pitch <= opts.high_semitones,
            melisma_candidate,
            two_mora,
        });
    }

    // DAW の MIDI は 1 tick ずれることがあるので、拍の吸着幅だけ閾値を緩める
    let group_gap = quarters_to_ticks(opts.phrase.group_rest_quarters, ppq)
        .saturating_sub(quarters_to_ticks(opts.beat_tolerance_quarters, ppq))
        .max(1);
    let mut groups: Vec<u32> = Vec::new();
    let mut prev_end: Option<u64> = None;
    for (n, _) in group {
        let splits = prev_end.is_none_or(|end| n.tick.saturating_sub(end) >= group_gap);
        match groups.last_mut() {
            Some(count) if !splits => *count = count.saturating_add(1),
            _ => groups.push(1),
        }
        prev_end = Some(n.tick.saturating_add(n.dur));
    }

    let typical = u32::try_from(notes.len()).unwrap_or(u32::MAX);
    Phrase {
        id: u32::try_from(id).unwrap_or(u32::MAX),
        bar: group.first().map_or(1, |(_, i)| i.bar),
        start_tick: group.first().map_or(0, |(n, _)| n.tick),
        end_tick: group
            .last()
            .map_or(0, |(n, _)| n.tick.saturating_add(n.dur)),
        notes,
        groups,
        capacity: Capacity {
            min: typical.saturating_sub(melisma_candidates),
            typical,
            max: u32::try_from(max_capacity).unwrap_or(u32::MAX),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::melody::TimeSignatureChange;

    const PPQ: u16 = 480;

    fn n(tick: u64, dur: u64, pitch: u8) -> RawNote {
        RawNote { tick, dur, pitch }
    }

    fn meter() -> MeterMap {
        MeterMap::new(
            &[TimeSignatureChange {
                tick: 0,
                num: 4,
                den: 4,
            }],
            PPQ,
            30,
            240,
            &[],
        )
    }

    fn build(notes: &[RawNote], opts: &AnalyzeOptions) -> Vec<Phrase> {
        build_phrases(notes, &meter(), PPQ, opts)
    }

    fn lens(p: &[Phrase]) -> Vec<usize> {
        p.iter().map(|p| p.notes.len()).collect()
    }

    #[test]
    fn rest_equal_to_threshold_splits_the_phrase() {
        // 休符 480 tick（4 分音符 1 つ）が既定の閾値ちょうど
        let p = build(
            &[n(0, 480, 60), n(960, 480, 60)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(lens(&p), vec![1, 1]);
    }

    #[test]
    fn rest_shorter_than_threshold_does_not_split() {
        let p = build(
            &[n(0, 480, 60), n(959, 480, 60)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(lens(&p), vec![2]);
    }

    fn groups_of(notes: &[RawNote], opts: &AnalyzeOptions) -> Vec<Vec<u32>> {
        build(notes, opts).into_iter().map(|p| p.groups).collect()
    }

    #[test]
    fn phrase_without_rests_is_one_group() {
        let g = groups_of(
            &[n(0, 240, 60), n(240, 240, 62), n(480, 240, 64)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(g, vec![vec![3]]);
    }

    #[test]
    fn sixteenth_rest_splits_groups() {
        // 16 分休符 120 tick が既定の閾値ちょうど
        let g = groups_of(
            &[n(0, 240, 60), n(240, 240, 62), n(600, 240, 64)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(g, vec![vec![2, 1]]);
    }

    #[test]
    fn sixteenth_rest_one_tick_short_still_splits_groups() {
        let g = groups_of(
            &[n(0, 240, 60), n(359, 240, 62)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(g, vec![vec![1, 1]]);
    }

    #[test]
    fn gap_shorter_than_threshold_minus_beat_tolerance_does_not_split() {
        // 閾値 120 から吸着幅 30 を引いた 90 tick 未満の隙間はつながる
        let g = groups_of(
            &[n(0, 240, 60), n(329, 240, 62)],
            &AnalyzeOptions::default(),
        );
        assert_eq!(g, vec![vec![2]]);
    }

    #[test]
    fn groups_sum_to_note_count() {
        let notes = [
            n(0, 120, 60),
            n(120, 120, 62),
            n(360, 120, 64),
            n(480, 120, 65),
            n(840, 120, 67),
        ];
        for p in build(&notes, &AnalyzeOptions::default()) {
            assert_eq!(p.groups.iter().sum::<u32>() as usize, p.notes.len());
        }
        assert_eq!(
            groups_of(&notes, &AnalyzeOptions::default()),
            vec![vec![2, 2, 1]]
        );
    }

    #[test]
    fn custom_group_threshold_changes_groups() {
        let notes = [n(0, 240, 60), n(360, 240, 62)];
        let mut opts = AnalyzeOptions::default();
        opts.phrase.group_rest_quarters = 0.5;
        assert_eq!(groups_of(&notes, &opts), vec![vec![2]]);
        opts.phrase.group_rest_quarters = 0.25;
        assert_eq!(groups_of(&notes, &opts), vec![vec![1, 1]]);
    }

    #[test]
    fn long_phrases_are_split_at_barlines_by_max_bars() {
        let mut opts = AnalyzeOptions::default();
        opts.phrase.rest_quarters = 100.0;
        opts.phrase.max_bars = 2;
        let notes: Vec<RawNote> = (0..6).map(|b| n(b * 1920, 480, 60)).collect();
        let p = build(&notes, &opts);
        assert_eq!(lens(&p), vec![2, 2, 2]);
        assert_eq!(p.iter().map(|p| p.bar).collect::<Vec<_>>(), vec![1, 3, 5]);
    }

    #[test]
    fn default_max_bars_is_four() {
        let mut opts = AnalyzeOptions::default();
        opts.phrase.rest_quarters = 100.0;
        let notes: Vec<RawNote> = (0..6).map(|b| n(b * 1920, 480, 60)).collect();
        assert_eq!(lens(&build(&notes, &opts)), vec![4, 2]);
    }

    #[test]
    fn note_indices_are_global_across_phrases() {
        let p = build(
            &[n(0, 480, 60), n(480, 480, 60), n(2880, 480, 60)],
            &AnalyzeOptions::default(),
        );
        let idx: Vec<u32> = p
            .iter()
            .flat_map(|p| p.notes.iter().map(|n| n.idx))
            .collect();
        assert_eq!(idx, vec![0, 1, 2]);
        assert_eq!(p[1].id, 1);
    }

    #[test]
    fn phrase_boundaries_follow_first_and_last_notes() {
        let p = build(
            &[n(100, 200, 60), n(300, 400, 62)],
            &AnalyzeOptions::default(),
        );
        assert_eq!((p[0].start_tick, p[0].end_tick), (100, 700));
    }

    #[test]
    fn notes_at_or_above_long_threshold_are_long() {
        let p = build(
            &[n(0, 480, 60), n(480, 479, 60)],
            &AnalyzeOptions::default(),
        );
        let long: Vec<bool> = p[0].notes.iter().map(|n| n.long).collect();
        assert_eq!(long, vec![true, false]);
    }

    #[test]
    fn notes_within_threshold_of_the_top_are_high() {
        let p = build(
            &[
                n(0, 240, 60),
                n(240, 240, 64),
                n(480, 240, 67),
                n(720, 240, 66),
            ],
            &AnalyzeOptions::default(),
        );
        let high: Vec<bool> = p[0].notes.iter().map(|n| n.high).collect();
        assert_eq!(high, vec![false, false, true, true]);
    }

    #[test]
    fn narrow_range_phrase_has_no_high_notes() {
        let p = build(
            &[n(0, 240, 60), n(240, 240, 61), n(480, 240, 62)],
            &AnalyzeOptions::default(),
        );
        assert!(p[0].notes.iter().all(|n| !n.high));
    }

    #[test]
    fn capacity_counts_notes_packing_and_melisma_candidates() {
        // 強拍の 4 分、弱拍の 8 分 2 つ（同音・2 度以内）、中拍の 4 分
        let p = build(
            &[
                n(0, 480, 60),
                n(480, 240, 62),
                n(720, 240, 62),
                n(960, 480, 67),
            ],
            &AnalyzeOptions::default(),
        );
        assert_eq!(
            p[0].capacity,
            Capacity {
                min: 2,
                typical: 4,
                max: 8
            }
        );
        let flags: Vec<(bool, bool)> = p[0]
            .notes
            .iter()
            .map(|n| (n.melisma_candidate, n.two_mora))
            .collect();
        assert_eq!(
            flags,
            vec![(false, true), (true, true), (true, true), (false, true)]
        );
    }

    #[test]
    fn notes_shorter_than_two_moras_are_not_two_mora() {
        // 16 分音符は最小のモーラ長ちょうどなので 1 モーラ分
        let p = build(
            &[n(0, 120, 60), n(120, 240, 60)],
            &AnalyzeOptions::default(),
        );
        let two: Vec<bool> = p[0].notes.iter().map(|n| n.two_mora).collect();
        assert_eq!(two, vec![false, true]);
        assert_eq!(p[0].capacity.max, 3);
    }

    #[test]
    fn capacity_min_uses_the_raised_beat_of_syncopated_notes() {
        let mut opts = AnalyzeOptions::default();
        opts.phrase.rest_quarters = 100.0;
        opts.capacity.melisma_max_quarters = 1.0;
        // 2 つ目は 3.5 拍目から小節頭をまたぐので強拍に引き上がり、メリスマ候補にならない
        let p = build(&[n(0, 480, 60), n(1680, 360, 60)], &opts);
        assert!(p[0].notes[1].syncopated);
        assert_eq!(p[0].capacity.min, 2);
    }
}
