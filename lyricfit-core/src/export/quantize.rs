//! 音符の境界を拍の格子に吸着させる。形式に依存しないので、複数の書き出し形式から使える。

/// 4 分音符単位の長さを tick に直す。負数・非有限は 0 になる。
/// 解析側（`melody::options`）の変換と同じ丸め方にそろえている。
pub(crate) fn quarters_to_ticks(quarters: f64, ppq: u16) -> u64 {
    let v = (quarters * f64::from(ppq)).round();
    if v.is_finite() && v > 0.0 {
        // f64 から u64 への `as` は範囲外を飽和させるので panic しない
        v as u64
    } else {
        0
    }
}

/// `tick` に最も近い格子点と、その距離。格子は 32 分音符と 16 分音符の 3 連の倍数の和集合。
/// 同じ距離なら小さいほうを選ぶ。
fn nearest_grid(tick: u64, a: u64, b: u64) -> Option<(u64, u64)> {
    let mut best: Option<(u64, u64)> = None;
    for step in [a, b] {
        if step == 0 {
            return None;
        }
        let lo = tick / step * step;
        let hi = lo.checked_add(step)?;
        for p in [lo, hi] {
            let d = p.abs_diff(tick);
            if best.is_none_or(|(bp, bd)| d < bd || (d == bd && p < bp)) {
                best = Some((p, d));
            }
        }
    }
    best
}

fn snap_tick(tick: u64, a: u64, b: u64, tol: u64) -> u64 {
    match nearest_grid(tick, a, b) {
        Some((p, d)) if d <= tol => p,
        _ => tick,
    }
}

/// 音符 `(tick, dur)` の始まりと終わりを、許容幅 `tol` tick 以内の最も近い格子点に吸着させる。
///
/// 入力は tick の昇順で重ならないこと。`ppq` が 24 で割り切れないときは格子が整数にならないので、
/// 何もしない。結果が壊れる（長さ 0・重なり）場合も入力をそのまま返す。
pub(crate) fn snap_notes(notes: &[(u64, u64)], ppq: u16, tol: u64) -> Vec<(u64, u64)> {
    if tol == 0 || ppq == 0 || !ppq.is_multiple_of(24) {
        return notes.to_vec();
    }
    let a = u64::from(ppq / 8);
    let b = u64::from(ppq / 6);

    let mut originals: Vec<(u64, u64)> = Vec::with_capacity(notes.len());
    // (始まり, 終わり, 元の位置に戻したか)
    let mut spans: Vec<(u64, u64, bool)> = Vec::with_capacity(notes.len());
    for &(tick, dur) in notes {
        let Some(end) = tick.checked_add(dur) else {
            return notes.to_vec();
        };
        originals.push((tick, end));
        let (s, e) = (snap_tick(tick, a, b, tol), snap_tick(end, a, b, tol));
        // 短い音符は両端が同じ格子点に潰れるので、元の位置に戻す
        spans.push(if e > s {
            (s, e, false)
        } else {
            (tick, end, true)
        });
    }

    // 戻した音符は動かさず、重なった隣の音符のほうを縮める。吸着した音符同士は、
    // 吸着が単調なので重ならない
    for i in 1..spans.len() {
        let (ps, pe, prev_restored) = spans[i - 1];
        let (s, e, restored) = spans[i];
        if s >= pe {
            continue;
        }
        if restored {
            if s > ps {
                spans[i - 1].1 = s;
            }
        } else if prev_restored {
            spans[i] = if pe < e {
                (pe, e, false)
            } else {
                // 元の始まりは、戻した前の音符の終わり以降にある
                let (t, end) = originals[i];
                (t, end, true)
            };
        }
    }

    let valid = spans.iter().all(|&(s, e, _)| e > s) && spans.windows(2).all(|w| w[0].1 <= w[1].0);
    if !valid {
        return notes.to_vec();
    }
    spans.into_iter().map(|(s, e, _)| (s, e - s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPQ: u16 = 480;

    #[test]
    fn onset_one_tick_early_snaps_to_the_grid() {
        let out = snap_notes(&[(1919, 241)], PPQ, 30);
        assert_eq!(out, [(1920, 240)]);
    }

    #[test]
    fn note_length_361_becomes_360() {
        let out = snap_notes(&[(1560, 361)], PPQ, 30);
        assert_eq!(out, [(1560, 360)]);
    }

    #[test]
    fn triplet_grid_points_are_unchanged() {
        let notes = [(0, 160), (160, 160), (320, 160), (480, 480)];
        assert_eq!(snap_notes(&notes, PPQ, 30), notes);
    }

    #[test]
    fn zero_tolerance_leaves_notes_unchanged() {
        let notes = [(1919, 241), (2160, 361)];
        assert_eq!(snap_notes(&notes, PPQ, 0), notes);
    }

    #[test]
    fn ppq_not_divisible_by_24_is_unchanged() {
        let notes = [(1, 99), (100, 101)];
        assert_eq!(snap_notes(&notes, 100, 10), notes);
    }

    #[test]
    fn boundary_farther_than_tolerance_is_left_alone() {
        // 格子点 60 と 80 から 10 以上離れた位置
        let out = snap_notes(&[(70, 100)], PPQ, 5);
        assert_eq!(out, [(70, 100)]);
    }

    #[test]
    fn collapsing_note_is_restored_without_overlap() {
        let notes = [(0, 479), (479, 2), (600, 360)];
        let out = snap_notes(&notes, PPQ, 30);
        assert_eq!(out[1], (479, 2));
        assert!(out.iter().all(|&(_, d)| d > 0));
        assert!(out.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
    }

    #[test]
    fn note_after_restored_short_note_keeps_distant_snapping() {
        let notes = [(0, 240), (240, 30), (270, 210), (480, 1439), (1919, 481)];
        let out = snap_notes(&notes, PPQ, 30);
        assert_eq!(
            out,
            [(0, 240), (240, 30), (270, 210), (480, 1440), (1920, 480)]
        );
    }

    #[test]
    fn output_is_sorted_and_non_overlapping() {
        let mut notes = Vec::new();
        let mut cursor = 3u64;
        for i in 0..200u64 {
            let gap = (i * 7) % 5;
            let dur = 1 + (i * 37) % 300;
            cursor += gap;
            notes.push((cursor, dur));
            cursor += dur;
        }
        for tol in [0, 1, 10, 30, 60] {
            let out = snap_notes(&notes, PPQ, tol);
            assert_eq!(out.len(), notes.len());
            assert!(out.iter().all(|&(_, d)| d > 0), "tol={tol}");
            assert!(
                out.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0),
                "tol={tol}"
            );
        }
    }
}
