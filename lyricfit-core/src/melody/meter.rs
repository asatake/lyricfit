//! 拍子記号から、音符の小節番号と拍の強さを求める。

use super::{BeatStrength, MeterPattern, TimeSignatureChange};

/// 音符の開始位置から求めた拍節情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BeatInfo {
    pub bar: u32,
    pub beat: BeatStrength,
    pub syncopated: bool,
}

/// 拍子の格子だけで決めた小節 1 つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BarSpan {
    /// 1 始まりの小節番号
    pub number: u32,
    pub start: u64,
    pub end: u64,
    pub num: u8,
    pub den: u16,
}

/// 列挙する小節数の上限。壊れた入力で巨大な配列を作らないための歯止め。
const MAX_BARS: u64 = 1_000_000;

/// 拍子が変わらない区間。
#[derive(Debug, Clone)]
struct Segment {
    tick: u64,
    num: u8,
    den: u16,
    /// この区間の最初の小節の番号
    bar_base: u32,
    pattern: Vec<BeatStrength>,
}

/// 拍子変更ごとの小節の区間。
///
/// 位置の計算は「tick × 分母」の整数（u128）で行う。`1/den` 単位の長さが
/// `4 × PPQ / den` tick で割り切れない PPQ でも、丸め誤差と 0 除算を避けられる。
#[derive(Debug, Clone)]
pub(crate) struct MeterMap {
    segments: Vec<Segment>,
    /// 分母を掛けた座標系での、`1/den` 単位 1 つの長さ（= 4 × PPQ）
    grid: u128,
    tolerance: u64,
    syncopation: u64,
}

fn compound_beat_heads(beats: usize) -> Vec<BeatStrength> {
    use BeatStrength::{Medium, Strong, Weak};
    match beats {
        2 => vec![Strong, Medium],
        3 => vec![Strong, Weak, Weak],
        4 => vec![Strong, Weak, Medium, Weak],
        n => (0..n).map(|i| if i == 0 { Strong } else { Weak }).collect(),
    }
}

/// 拍子の既定の強弱パターン（`1/den` 単位で `num` 個）。
pub(crate) fn default_pattern(num: u8) -> Vec<BeatStrength> {
    use BeatStrength::{Medium, Strong, Weak};
    let n = usize::from(num);
    if num > 3 && num.is_multiple_of(3) {
        let heads = compound_beat_heads(n / 3);
        (0..n)
            .map(|i| {
                if i % 3 == 0 {
                    heads.get(i / 3).copied().unwrap_or(Weak)
                } else {
                    Weak
                }
            })
            .collect()
    } else {
        (0..n)
            .map(|i| match i {
                0 => Strong,
                2 if num == 4 => Medium,
                _ => Weak,
            })
            .collect()
    }
}

fn is_accent(b: BeatStrength) -> bool {
    matches!(b, BeatStrength::Strong | BeatStrength::Medium)
}

impl MeterMap {
    /// `time_signatures` は tick 昇順で、分子・分母が 1 以上のものだけを使う。
    /// 空なら 4/4 を tick 0 に置く。
    pub(crate) fn new(
        time_signatures: &[TimeSignatureChange],
        ppq: u16,
        tolerance_ticks: u64,
        syncopation_ticks: u64,
        overrides: &[MeterPattern],
    ) -> Self {
        let grid = u128::from(ppq).max(1) * 4;
        let valid: Vec<&TimeSignatureChange> = time_signatures
            .iter()
            .filter(|t| t.num > 0 && t.den > 0)
            .collect();

        let mut segments = Vec::new();
        let mut base: u32 = 1;
        for (i, t) in valid.iter().enumerate() {
            let pattern = overrides
                .iter()
                .rev()
                .find(|p| p.num == t.num && p.den == t.den)
                .map_or_else(|| default_pattern(t.num), |p| p.pattern.clone());
            segments.push(Segment {
                tick: t.tick,
                num: t.num,
                den: t.den,
                bar_base: base,
                pattern,
            });
            if let Some(next) = valid.get(i + 1) {
                let len = u128::from(next.tick.saturating_sub(t.tick)) * u128::from(t.den);
                let bar_len = u128::from(t.num) * grid;
                // 小節の途中で拍子が変わった場合、その小節は短い 1 小節として数える
                let bars = u32::try_from(len.div_ceil(bar_len)).unwrap_or(u32::MAX);
                base = base.saturating_add(bars);
            }
        }
        if segments.is_empty() {
            segments.push(Segment {
                tick: 0,
                num: 4,
                den: 4,
                bar_base: 1,
                pattern: default_pattern(4),
            });
        }
        Self {
            segments,
            grid,
            tolerance: tolerance_ticks,
            syncopation: syncopation_ticks,
        }
    }

    /// tick 0 から `end` を含む小節までを、拍子の格子だけで列挙する（吸着しない）。
    ///
    /// 拍子が小節の途中で変わると、その小節は変更位置で終わる短い 1 小節になる。
    /// 小節線が整数 tick にならない拍子（例: PPQ 480 の 1/256 拍子）や、
    /// 小節数が多すぎるときは `None`。最初の区間は tick 0 から始まるものとして扱う。
    pub(crate) fn bars_until(&self, end: u64) -> Option<Vec<BarSpan>> {
        let mut bars = Vec::new();
        let mut number: u32 = 1;
        for (i, seg) in self.segments.iter().enumerate() {
            // `end` より後の区間は小節を作らないので、その拍子が整数 tick にならなくても失敗させない。
            // 抜けずに飛ばすのは、逆順の拍子が後ろにあるとき、呼び出し側が小節の不連続で検出できるようにするため
            if i > 0 && seg.tick >= end {
                continue;
            }
            let scaled_len = u128::from(seg.num) * self.grid;
            let den = u128::from(seg.den);
            if !scaled_len.is_multiple_of(den) {
                return None;
            }
            let bar_len = u64::try_from(scaled_len / den).ok()?;
            let origin = if i == 0 { 0 } else { seg.tick };
            let limit = self.segments.get(i + 1).map(|n| n.tick);
            let mut start = origin;
            while limit.is_none_or(|l| start < l) && (start < end || (i == 0 && bars.is_empty())) {
                let natural_end = start.checked_add(bar_len)?;
                bars.push(BarSpan {
                    number,
                    start,
                    end: limit.map_or(natural_end, |l| natural_end.min(l)),
                    num: seg.num,
                    den: seg.den,
                });
                if bars.len() as u64 > MAX_BARS {
                    return None;
                }
                number = number.checked_add(1)?;
                start = natural_end;
            }
        }
        Some(bars)
    }

    /// 開始 `tick`、終了 `end` の音符の小節番号と拍の強さを返す。
    ///
    /// 開始が拍の格子点から吸着幅以内なら、その格子点にあるとみなす。
    /// 弱い位置で始まり、直後の強拍・中拍をまたぐ音符は、その拍の強さに引き上げる。
    pub(crate) fn locate(&self, tick: u64, end: u64) -> BeatInfo {
        let mut idx = self
            .segments
            .partition_point(|s| s.tick <= tick)
            .saturating_sub(1);
        let Some(first) = self.segments.get(idx) else {
            return BeatInfo {
                bar: 1,
                beat: BeatStrength::Weak,
                syncopated: false,
            };
        };

        let scaled = u128::from(tick.saturating_sub(first.tick)) * u128::from(first.den);
        let tol = u128::from(self.tolerance) * u128::from(first.den);
        let nearest = (scaled + self.grid / 2) / self.grid;
        let snapped = nearest * self.grid;
        let on_grid = snapped.abs_diff(scaled) <= tol;

        // k: 区間内の格子点番号（吸着しないときは直前の格子点）、onset: 区間内の開始位置
        let (mut k, mut onset) = if on_grid {
            (nearest, snapped)
        } else {
            (scaled / self.grid, scaled)
        };
        if on_grid
            && let Some(next) = self.segments.get(idx + 1)
            && snapped >= u128::from(next.tick.saturating_sub(first.tick)) * u128::from(first.den)
        {
            // 次の拍子に切り替わる位置への吸着は、新しい区間の先頭として扱う
            idx += 1;
            k = 0;
            onset = 0;
        }
        let Some(seg) = self.segments.get(idx) else {
            return BeatInfo {
                bar: 1,
                beat: BeatStrength::Weak,
                syncopated: false,
            };
        };

        let num = u128::from(seg.num);
        let bar = seg
            .bar_base
            .saturating_add(u32::try_from(k / num).unwrap_or(u32::MAX));
        let unit = usize::try_from(k % num).unwrap_or(0);
        let beat = if on_grid {
            seg.pattern.get(unit).copied().unwrap_or(BeatStrength::Weak)
        } else {
            BeatStrength::Weak
        };

        if beat == BeatStrength::Weak
            && let Some(raised) = self.syncopated_beat(idx, seg, k, onset, end)
        {
            return BeatInfo {
                bar,
                beat: raised,
                syncopated: true,
            };
        }
        BeatInfo {
            bar,
            beat,
            syncopated: false,
        }
    }

    /// 開始位置 `onset` の後ろにある最初の強拍・中拍が近く、音符がそれをまたぐなら、その強さを返す。
    fn syncopated_beat(
        &self,
        idx: usize,
        seg: &Segment,
        k: u128,
        onset: u128,
        end: u64,
    ) -> Option<BeatStrength> {
        let den = u128::from(seg.den);
        let max_dist = u128::from(self.syncopation) * den;
        let tol = u128::from(self.tolerance) * den;
        let end_scaled = u128::from(end.saturating_sub(seg.tick)) * den;
        let next = self.segments.get(idx + 1);
        let boundary = next.map(|n| u128::from(n.tick.saturating_sub(seg.tick)) * den);
        let num = u128::from(seg.num);

        // パターンは小節ごとに繰り返すので、1 小節分探して見つからなければ強・中拍は無い
        for step in 1..=num {
            let j = k + step;
            let mut pos = j * self.grid;
            let mut strength = seg
                .pattern
                .get(usize::try_from(j % num).unwrap_or(0))
                .copied()
                .unwrap_or(BeatStrength::Weak);
            let mut crossed = false;
            if let (Some(b), Some(n)) = (boundary, next)
                && pos >= b
            {
                pos = b;
                strength = n.pattern.first().copied().unwrap_or(BeatStrength::Weak);
                crossed = true;
            }
            if pos.saturating_sub(onset) > max_dist {
                return None;
            }
            if is_accent(strength) {
                return (end_scaled > pos + tol).then_some(strength);
            }
            if crossed {
                return None;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::BeatStrength::{Medium, Strong, Weak};
    use super::*;

    const PPQ: u16 = 480;

    fn ts(tick: u64, num: u8, den: u16) -> TimeSignatureChange {
        TimeSignatureChange { tick, num, den }
    }

    fn meter(sigs: &[TimeSignatureChange]) -> MeterMap {
        MeterMap::new(sigs, PPQ, 30, 240, &[])
    }

    /// 食いの判定に影響しないよう、ごく短い音符として位置を求める。
    fn at(m: &MeterMap, tick: u64) -> (u32, BeatStrength) {
        let info = m.locate(tick, tick + 1);
        assert!(!info.syncopated);
        (info.bar, info.beat)
    }

    fn pattern_of(sigs: &[TimeSignatureChange], unit_ticks: u64, n: u64) -> Vec<BeatStrength> {
        let m = meter(sigs);
        (0..n).map(|i| at(&m, i * unit_ticks).1).collect()
    }

    #[test]
    fn four_four_is_strong_weak_medium_weak() {
        assert_eq!(
            pattern_of(&[ts(0, 4, 4)], 480, 4),
            vec![Strong, Weak, Medium, Weak]
        );
    }

    #[test]
    fn three_four_and_two_four_have_only_the_downbeat_strong() {
        assert_eq!(pattern_of(&[ts(0, 3, 4)], 480, 3), vec![Strong, Weak, Weak]);
        assert_eq!(pattern_of(&[ts(0, 2, 4)], 480, 2), vec![Strong, Weak]);
    }

    #[test]
    fn six_eight_marks_only_beat_heads() {
        assert_eq!(
            pattern_of(&[ts(0, 6, 8)], 240, 6),
            vec![Strong, Weak, Weak, Medium, Weak, Weak]
        );
    }

    #[test]
    fn twelve_eight_has_four_beats() {
        let got = pattern_of(&[ts(0, 12, 8)], 240, 12);
        let mut want = vec![Weak; 12];
        want[0] = Strong;
        want[6] = Medium;
        assert_eq!(got, want);
    }

    #[test]
    fn offbeats_are_weak() {
        let m = meter(&[ts(0, 4, 4)]);
        assert_eq!(at(&m, 240), (1, Weak));
        assert_eq!(at(&m, 1200), (1, Weak));
    }

    #[test]
    fn bar_number_increments_at_barlines() {
        let m = meter(&[ts(0, 4, 4)]);
        assert_eq!(at(&m, 1920), (2, Strong));
        assert_eq!(at(&m, 1920 + 960), (2, Medium));
        assert_eq!(at(&m, 1920 * 3), (4, Strong));
    }

    #[test]
    fn bars_are_counted_in_the_new_meter_after_a_change() {
        let m = meter(&[ts(0, 4, 4), ts(3840, 3, 4)]);
        assert_eq!(at(&m, 3840), (3, Strong));
        assert_eq!(at(&m, 3840 + 480), (3, Weak));
        assert_eq!(at(&m, 3840 + 1440), (4, Strong));
    }

    #[test]
    fn mid_bar_meter_change_starts_a_new_bar() {
        let m = meter(&[ts(0, 4, 4), ts(960, 3, 4)]);
        assert_eq!(at(&m, 960), (2, Strong));
        assert_eq!(at(&m, 960 + 1440), (3, Strong));
    }

    #[test]
    fn notes_near_a_downbeat_snap_to_it() {
        let m = meter(&[ts(0, 4, 4)]);
        assert_eq!(at(&m, 1920 - 10), (2, Strong));
        assert_eq!(at(&m, 1920 + 10), (2, Strong));
        assert_eq!(at(&m, 1920 - 30), (2, Strong));
    }

    #[test]
    fn notes_outside_tolerance_do_not_snap() {
        let m = meter(&[ts(0, 4, 4)]);
        assert_eq!(at(&m, 1920 - 100), (1, Weak));
        assert_eq!(at(&m, 1920 + 100), (2, Weak));
    }

    #[test]
    fn note_just_before_a_meter_change_snaps_to_the_new_meter() {
        let m = meter(&[ts(0, 4, 4), ts(1920, 3, 4)]);
        assert_eq!(at(&m, 1920 - 10), (2, Strong));
    }

    #[test]
    fn pattern_override_takes_precedence() {
        let over = MeterPattern {
            num: 4,
            den: 4,
            pattern: vec![Strong, Medium, Strong, Medium],
        };
        let m = MeterMap::new(&[ts(0, 4, 4)], PPQ, 30, 240, &[over]);
        assert_eq!(at(&m, 480).1, Medium);
        assert_eq!(at(&m, 960).1, Strong);
    }

    #[test]
    fn empty_time_signatures_default_to_four_four() {
        let m = meter(&[]);
        assert_eq!(at(&m, 1920), (2, Strong));
    }

    #[test]
    fn anticipation_across_a_downbeat_is_raised_to_strong() {
        let m = meter(&[ts(0, 4, 4)]);
        let info = m.locate(1920 - 240, 1920 + 240);
        assert_eq!(
            info,
            BeatInfo {
                bar: 1,
                beat: Strong,
                syncopated: true
            }
        );
    }

    #[test]
    fn note_ending_before_the_downbeat_is_not_syncopated() {
        let m = meter(&[ts(0, 4, 4)]);
        let info = m.locate(1920 - 240, 1920 - 10);
        assert_eq!(
            info,
            BeatInfo {
                bar: 1,
                beat: Weak,
                syncopated: false
            }
        );
    }

    #[test]
    fn accent_beyond_max_distance_is_not_raised() {
        let m = meter(&[ts(0, 4, 4)]);
        let info = m.locate(1440, 1920 + 480);
        assert_eq!(
            info,
            BeatInfo {
                bar: 1,
                beat: Weak,
                syncopated: false
            }
        );
    }

    #[test]
    fn anticipation_across_beat_three_is_raised_to_medium() {
        let m = meter(&[ts(0, 4, 4)]);
        let info = m.locate(960 - 240, 960 + 240);
        assert_eq!(
            info,
            BeatInfo {
                bar: 1,
                beat: Medium,
                syncopated: true
            }
        );
    }

    #[test]
    fn anticipation_across_a_meter_change_takes_the_new_downbeat() {
        let m = meter(&[ts(0, 4, 4), ts(1920, 3, 4)]);
        let info = m.locate(1920 - 240, 1920 + 240);
        assert_eq!(
            info,
            BeatInfo {
                bar: 1,
                beat: Strong,
                syncopated: true
            }
        );
    }

    fn spans(m: &MeterMap, end: u64) -> Vec<(u32, u64, u64, u8, u16)> {
        m.bars_until(end)
            .expect("列挙できること")
            .iter()
            .map(|b| (b.number, b.start, b.end, b.num, b.den))
            .collect()
    }

    #[test]
    fn bars_follow_the_grid_in_four_four() {
        let m = meter(&[ts(0, 4, 4)]);
        assert_eq!(
            spans(&m, 2000),
            vec![(1, 0, 1920, 4, 4), (2, 1920, 3840, 4, 4)]
        );
        // 終端がちょうど小節線なら、次の小節は作らない
        assert_eq!(spans(&m, 1920), vec![(1, 0, 1920, 4, 4)]);
    }

    #[test]
    fn bars_exist_even_for_zero_end() {
        assert_eq!(spans(&meter(&[]), 0), vec![(1, 0, 1920, 4, 4)]);
    }

    #[test]
    fn bars_in_three_four_and_six_eight() {
        assert_eq!(
            spans(&meter(&[ts(0, 3, 4)]), 1500),
            vec![(1, 0, 1440, 3, 4), (2, 1440, 2880, 3, 4)]
        );
        assert_eq!(
            spans(&meter(&[ts(0, 6, 8)]), 1500),
            vec![(1, 0, 1440, 6, 8), (2, 1440, 2880, 6, 8)]
        );
    }

    #[test]
    fn meter_change_on_a_bar_line_continues_numbering() {
        let m = meter(&[ts(0, 4, 4), ts(1920, 3, 4)]);
        assert_eq!(
            spans(&m, 3400),
            vec![
                (1, 0, 1920, 4, 4),
                (2, 1920, 3360, 3, 4),
                (3, 3360, 4800, 3, 4)
            ]
        );
    }

    #[test]
    fn meter_change_inside_a_bar_makes_a_short_bar() {
        let m = meter(&[ts(0, 4, 4), ts(2400, 3, 4)]);
        assert_eq!(
            spans(&m, 3000),
            vec![
                (1, 0, 1920, 4, 4),
                (2, 1920, 2400, 4, 4),
                (3, 2400, 3840, 3, 4)
            ]
        );
        // MeterMap の小節番号の数え方と一致する
        assert_eq!(m.locate(2400, 2401).bar, 3);
    }

    #[test]
    fn non_integer_bar_lines_are_none() {
        let m = MeterMap::new(&[ts(0, 1, 256)], PPQ, 30, 240, &[]);
        assert_eq!(m.bars_until(100), None);
    }

    #[test]
    fn meter_after_the_end_is_ignored_even_if_not_integer() {
        // 1/64 拍子は PPQ 100 で小節線が 6.25 tick になる
        let m = MeterMap::new(&[ts(0, 4, 4), ts(800, 1, 64)], 100, 0, 0, &[]);
        assert_eq!(spans(&m, 100), vec![(1, 0, 400, 4, 4)]);
        assert_eq!(m.bars_until(801), None);
    }

    #[test]
    fn too_many_bars_are_none() {
        assert_eq!(meter(&[ts(0, 1, 4)]).bars_until(u64::MAX), None);
    }
}
