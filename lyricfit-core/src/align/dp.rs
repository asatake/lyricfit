//! 1 フレーズの音符列と 1 行の歌う単位列を、動的計画法で対応づける。
//!
//! コストの項目はすべて 1 回の遷移だけで決まるため、最小コストは経路上の内訳の合計と一致する。

use crate::lang::{LyricLine, Stress, UnitKind, WordClass};
use crate::melody::{BeatStrength, Note, Phrase};

use super::CostBreakdown;
use super::accent::{Level, unit_pitch_levels};
use super::options::AlignOptions;

/// 直前の操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Last {
    Start,
    Sung,
    Rest,
    Dropped,
}

const LASTS: [Last; 4] = [Last::Start, Last::Sung, Last::Rest, Last::Dropped];

impl Last {
    fn index(self) -> usize {
        match self {
            Last::Start => 0,
            Last::Sung => 1,
            Last::Rest => 2,
            Last::Dropped => 3,
        }
    }
}

/// 遷移の種類。並びは同コスト時の優先順。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Sing,
    PackSpecial,
    Pack,
    Split,
    Hold,
    Rest,
    Drop,
}

const KINDS: [Kind; 7] = [
    Kind::Sing,
    Kind::PackSpecial,
    Kind::Pack,
    Kind::Split,
    Kind::Hold,
    Kind::Rest,
    Kind::Drop,
];

impl Kind {
    fn notes(self) -> usize {
        usize::from(self != Kind::Drop)
    }

    fn units(self) -> usize {
        match self {
            Kind::Sing | Kind::Drop => 1,
            Kind::PackSpecial | Kind::Pack | Kind::Split => 2,
            Kind::Hold | Kind::Rest => 0,
        }
    }
}

/// 遷移で起きた事象。違反の報告に使う。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Events {
    /// 助詞が強拍に乗った
    pub particle_on_strong: bool,
    /// 特殊拍が強拍に乗った
    pub special_on_strong: bool,
    pub closed_on_long: bool,
    pub accent_mismatch: bool,
    /// 多音節語の強勢のない音節が強拍に乗った
    pub unstressed_on_strong: bool,
}

/// 経路の 1 手。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Step {
    pub kind: Kind,
    /// 音符の位置（フレーズ内の添字）。drop では次に使う音符の位置で、意味を持たない
    pub note: usize,
    /// 最初に置くモーラの添字。hold / rest では次に置くモーラの位置
    pub unit: usize,
    pub events: Events,
    pub cost: CostBreakdown,
}

/// 整列の結果。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Path {
    pub steps: Vec<Step>,
    pub cost: CostBreakdown,
}

struct Ctx<'a> {
    notes: &'a [Note],
    line: &'a LyricLine,
    levels: Vec<Option<(u32, Level)>>,
    opts: &'a AlignOptions,
}

fn is_special(kind: UnitKind) -> bool {
    matches!(kind, UnitKind::Sokuon | UnitKind::Hatsuon | UnitKind::Choon)
}

fn is_closed(kind: UnitKind) -> bool {
    matches!(kind, UnitKind::Sokuon | UnitKind::Hatsuon)
}

impl Ctx<'_> {
    fn unit_kind(&self, j: usize) -> Option<UnitKind> {
        self.line.units.get(j).map(|u| u.kind)
    }

    fn is_particle(&self, j: usize) -> bool {
        self.line
            .units
            .get(j)
            .and_then(|u| self.line.words.get(u.word as usize))
            .is_some_and(|w| w.class == WordClass::Particle)
    }

    /// 強勢の判定対象になる、強勢のない音節か。1 音節語は `stress_monosyllables` のときだけ対象にする。
    fn is_judged_unstressed(&self, j: usize) -> bool {
        let Some(unit) = self.line.units.get(j) else {
            return false;
        };
        if unit.stress != Some(Stress::Unstressed) {
            return false;
        }
        self.opts.stress_monosyllables
            || self
                .line
                .words
                .get(unit.word as usize)
                .is_some_and(|w| w.units.end.saturating_sub(w.units.start) >= 2)
    }

    /// 遷移の可否とコスト。置けない遷移は `None`。
    fn eval(&self, i: usize, j: usize, last: Last, kind: Kind) -> Option<(CostBreakdown, Events)> {
        let w = &self.opts.costs;
        let mut cost = CostBreakdown::default();
        let mut ev = Events::default();
        if i + kind.notes() > self.notes.len() || j + kind.units() > self.line.units.len() {
            return None;
        }
        match kind {
            Kind::Drop => {
                cost.dropped_mora = w.dropped_mora;
                return Some((cost, ev));
            }
            Kind::Rest => {
                cost.unused_note = w.unused_note;
                return Some((cost, ev));
            }
            Kind::Hold => {
                if last != Last::Sung {
                    return None;
                }
                if self.notes.get(i)?.melisma_candidate {
                    cost.melisma = w.melisma;
                } else {
                    cost.melisma_forced = w.melisma_forced;
                }
                return Some((cost, ev));
            }
            _ => {}
        }

        let note = self.notes.get(i)?;
        let first = self.unit_kind(j)?;
        let placed_last = match kind {
            Kind::Sing => first,
            _ => self.unit_kind(j + 1)?,
        };
        match kind {
            Kind::PackSpecial if !is_special(placed_last) => return None,
            Kind::Pack if !(self.opts.allow_pack && note.two_mora && !is_special(placed_last)) => {
                return None;
            }
            Kind::Split if !(self.opts.allow_split && note.two_mora) => return None,
            _ => {}
        }
        match kind {
            Kind::PackSpecial => cost.pack_special = w.pack_special,
            Kind::Pack => cost.pack = w.pack,
            Kind::Split => cost.split = w.split,
            _ => {}
        }

        let scale = match note.beat {
            BeatStrength::Strong => 1.0,
            BeatStrength::Medium => w.medium_beat_factor,
            BeatStrength::Weak => 0.0,
        };
        let strong = note.beat == BeatStrength::Strong;
        if self.is_particle(j) {
            cost.particle_on_strong = w.particle_on_strong * scale;
            ev.particle_on_strong = strong;
        }
        if self.is_judged_unstressed(j) {
            cost.unstressed_on_strong = w.unstressed_on_strong * scale;
            ev.unstressed_on_strong = strong;
        }
        if is_special(first) {
            cost.special_on_strong = w.special_on_strong * scale;
            ev.special_on_strong = strong;
        }
        if note.long && is_closed(placed_last) {
            cost.closed_on_long = w.closed_on_long;
            ev.closed_on_long = true;
        }
        if self.accent_mismatch(i, j, last) {
            cost.accent_mismatch = w.accent_mismatch;
            ev.accent_mismatch = true;
        }
        Some((cost, ev))
    }

    fn accent_mismatch(&self, i: usize, j: usize, last: Last) -> bool {
        if last != Last::Sung || i == 0 || j == 0 {
            return false;
        }
        let (Some(Some((pa, la))), Some(Some((pb, lb)))) =
            (self.levels.get(j - 1), self.levels.get(j))
        else {
            return false;
        };
        let (Some(prev), Some(cur)) = (self.notes.get(i - 1), self.notes.get(i)) else {
            return false;
        };
        if pa != pb || la == lb {
            return false;
        }
        match (la, lb) {
            (Level::Low, Level::High) => cur.pitch < prev.pitch,
            _ => cur.pitch > prev.pitch,
        }
    }
}

/// 遷移後の `last`。
fn next_last(kind: Kind) -> Last {
    match kind {
        Kind::Rest => Last::Rest,
        Kind::Drop => Last::Dropped,
        _ => Last::Sung,
    }
}

/// 遷移前の `(i, j)`。
fn prev_pos(i: usize, j: usize, kind: Kind) -> Option<(usize, usize)> {
    Some((i.checked_sub(kind.notes())?, j.checked_sub(kind.units())?))
}

/// 1 フレーズの表の要素数の上限。要素 1 つは 10 バイトほどなので、約 40 MB。
/// 実際のフレーズ（数十音符 × 百単位ほど）には十分な余裕があり、
/// 巨大な入力でメモリを使い切ってサーバーごと落ちるのを防ぐ。
const MAX_CELLS: usize = 4_000_000;

/// `align` の表が上限に収まるか。
pub(crate) fn fits(notes: usize, units: usize) -> bool {
    notes
        .checked_add(1)
        .zip(units.checked_add(1))
        .and_then(|(n, m)| n.checked_mul(m))
        .and_then(|c| c.checked_mul(LASTS.len()))
        .is_some_and(|c| c <= MAX_CELLS)
}

pub(crate) fn align(phrase: &Phrase, line: &LyricLine, opts: &AlignOptions) -> Path {
    let ctx = Ctx {
        notes: &phrase.notes,
        line,
        levels: unit_pitch_levels(line),
        opts,
    };
    let (n, m) = (phrase.notes.len(), line.units.len());
    let size = (n + 1) * (m + 1) * LASTS.len();
    let slot = |i: usize, j: usize, l: Last| (i * (m + 1) + j) * LASTS.len() + l.index();

    let mut dist = vec![f64::INFINITY; size];
    let mut back: Vec<Option<(Last, Kind)>> = vec![None; size];
    if let Some(d) = dist.get_mut(slot(0, 0, Last::Start)) {
        *d = 0.0;
    }

    for i in 0..=n {
        for j in 0..=m {
            for last in LASTS {
                let from = dist.get(slot(i, j, last)).copied().unwrap_or(f64::INFINITY);
                if !from.is_finite() {
                    continue;
                }
                for kind in KINDS {
                    let Some((cost, _)) = ctx.eval(i, j, last, kind) else {
                        continue;
                    };
                    let to = slot(i + kind.notes(), j + kind.units(), next_last(kind));
                    let cand = from + cost.total();
                    if let Some(d) = dist.get_mut(to)
                        && cand < *d
                    {
                        *d = cand;
                        if let Some(b) = back.get_mut(to) {
                            *b = Some((last, kind));
                        }
                    }
                }
            }
        }
    }

    let mut best = Last::Start;
    let mut best_cost = f64::INFINITY;
    for last in LASTS {
        let d = dist.get(slot(n, m, last)).copied().unwrap_or(f64::INFINITY);
        if d < best_cost {
            best_cost = d;
            best = last;
        }
    }

    // 復元
    let mut rev: Vec<(usize, usize, Last, Kind)> = Vec::new();
    let (mut i, mut j, mut last) = (n, m, best);
    while let Some(Some((prev_last, kind))) = back.get(slot(i, j, last)).copied() {
        let Some((pi, pj)) = prev_pos(i, j, kind) else {
            break;
        };
        rev.push((pi, pj, prev_last, kind));
        (i, j, last) = (pi, pj, prev_last);
    }
    rev.reverse();

    let mut steps = Vec::with_capacity(rev.len());
    let mut total = CostBreakdown::default();
    for (i, j, last, kind) in rev {
        let (cost, events) = ctx.eval(i, j, last, kind).unwrap_or_default();
        total.add(&cost);
        steps.push(Step {
            kind,
            note: i,
            unit: j,
            events,
            cost,
        });
    }
    Path { steps, cost: total }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::testutil::{english_line, line_of, note, phrase_of, plain_line};
    use crate::lang::Stress::{Primary, Unstressed};
    use crate::lang::UnitKind::{Hatsuon, Normal, Sokuon};
    use crate::lang::WordClass::{Content, Particle};
    use BeatStrength::{Medium, Strong, Weak};

    fn kinds(p: &Path) -> Vec<Kind> {
        p.steps.iter().map(|s| s.kind).collect()
    }

    fn weak_notes(n: u32) -> Vec<Note> {
        (0..n).map(|i| note(i, Weak, 60)).collect()
    }

    #[test]
    fn equal_counts_only_sing_at_zero_cost() {
        let p = align(
            &phrase_of(weak_notes(3)),
            &plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        assert_eq!(kinds(&p), vec![Kind::Sing; 3]);
        assert_eq!(p.cost.total(), 0.0);
    }

    #[test]
    fn four_units_on_twelve_quarter_notes_leave_notes_unfilled() {
        let beats = [Strong, Weak, Medium, Weak];
        let notes: Vec<Note> = (0..12)
            .map(|i| note(i, beats[i as usize % 4], 60))
            .collect();
        let p = align(
            &phrase_of(notes),
            &plain_line(&["ア", "イ", "ウ", "エ"]),
            &AlignOptions::default(),
        );
        let unused = p
            .steps
            .iter()
            .filter(|s| {
                s.kind == Kind::Rest || (s.kind == Kind::Hold && s.cost.melisma_forced > 0.0)
            })
            .count();
        assert!(unused >= 8, "余った音符が数えられること: {unused}");
    }

    #[test]
    fn more_units_than_notes_use_pack() {
        let mut notes = weak_notes(2);
        if let Some(n) = notes.get_mut(0) {
            n.two_mora = true;
        }
        let p = align(
            &phrase_of(notes),
            &plain_line(&["ア", "イ", "ウ"]),
            &AlignOptions::default(),
        );
        assert_eq!(kinds(&p), vec![Kind::Pack, Kind::Sing]);
    }

    #[test]
    fn without_pack_and_split_units_are_dropped() {
        let mut notes = weak_notes(2);
        if let Some(n) = notes.get_mut(0) {
            n.two_mora = true;
        }
        let opts = AlignOptions {
            allow_pack: false,
            ..AlignOptions::default()
        };
        let p = align(&phrase_of(notes), &plain_line(&["ア", "イ", "ウ"]), &opts);
        assert_eq!(p.steps.iter().filter(|s| s.kind == Kind::Drop).count(), 1);
    }

    #[test]
    fn split_is_used_when_allowed() {
        let mut notes = weak_notes(2);
        if let Some(n) = notes.get_mut(0) {
            n.two_mora = true;
        }
        let opts = AlignOptions {
            allow_pack: false,
            allow_split: true,
            ..AlignOptions::default()
        };
        let p = align(&phrase_of(notes), &plain_line(&["ア", "イ", "ウ"]), &opts);
        assert_eq!(kinds(&p), vec![Kind::Split, Kind::Sing]);
    }

    #[test]
    fn special_mora_packs_without_allow_pack() {
        let line = line_of(
            &[("缶", Content, &[("カ", Normal), ("ン", Hatsuon)][..])],
            &[],
        );
        let opts = AlignOptions {
            allow_pack: false,
            ..AlignOptions::default()
        };
        let p = align(&phrase_of(weak_notes(1)), &line, &opts);
        assert_eq!(kinds(&p), vec![Kind::PackSpecial]);
        assert_eq!(p.cost.total(), opts.costs.pack_special);
    }

    #[test]
    fn particle_on_strong_costs_full_and_on_medium_scaled() {
        let line = line_of(&[("は", Particle, &[("ハ", Normal)][..])], &[]);
        let strong = align(
            &phrase_of(vec![note(0, Strong, 60)]),
            &line,
            &AlignOptions::default(),
        );
        assert_eq!(strong.cost.particle_on_strong, 1.5);
        assert!(strong.steps[0].events.particle_on_strong);
        let medium = align(
            &phrase_of(vec![note(0, Medium, 60)]),
            &line,
            &AlignOptions::default(),
        );
        assert_eq!(medium.cost.particle_on_strong, 0.75);
        assert!(!medium.steps[0].events.particle_on_strong);
    }

    fn happy() -> LyricLine {
        english_line(&[(
            "happy",
            &[("hap", Primary), ("py", Unstressed)][..],
            &[][..],
        )])
    }

    fn happy_with_second_on(beat: BeatStrength) -> Path {
        let notes = vec![note(0, Weak, 60), note(1, beat, 60)];
        align(&phrase_of(notes), &happy(), &AlignOptions::default())
    }

    #[test]
    fn unstressed_syllable_of_a_polysyllabic_word_on_strong_costs_full() {
        let p = happy_with_second_on(Strong);
        assert_eq!(p.cost.unstressed_on_strong, 1.5);
        assert!(p.steps[1].events.unstressed_on_strong);
        assert!(!p.steps[0].events.unstressed_on_strong);
    }

    #[test]
    fn unstressed_syllable_on_medium_is_scaled_and_not_flagged() {
        let p = happy_with_second_on(Medium);
        assert_eq!(p.cost.unstressed_on_strong, 0.75);
        assert!(!p.steps[1].events.unstressed_on_strong);
    }

    #[test]
    fn unstressed_syllable_on_weak_is_free() {
        let p = happy_with_second_on(Weak);
        assert_eq!(p.cost.total(), 0.0);
    }

    #[test]
    fn monosyllable_stress_is_judged_only_when_enabled() {
        let line = english_line(&[("the", &[("the", Unstressed)][..], &[][..])]);
        let phrase = || phrase_of(vec![note(0, Strong, 60)]);
        let off = align(&phrase(), &line, &AlignOptions::default());
        assert_eq!(off.cost.unstressed_on_strong, 0.0);
        let opts = AlignOptions {
            stress_monosyllables: true,
            ..AlignOptions::default()
        };
        let on = align(&phrase(), &line, &opts);
        assert_eq!(on.cost.unstressed_on_strong, 1.5);
        assert!(on.steps[0].events.unstressed_on_strong);
    }

    #[test]
    fn closed_mora_on_long_note_is_flagged() {
        let line = line_of(&[("ッ", Content, &[("ッ", Sokuon)][..])], &[]);
        let mut n = note(0, Weak, 60);
        n.long = true;
        let p = align(&phrase_of(vec![n]), &line, &AlignOptions::default());
        assert!(p.steps[0].events.closed_on_long);
    }

    fn accent_line() -> LyricLine {
        // 雨（型 1）の HL を、2 音符で歌う
        line_of(
            &[("雨", Content, &[("ア", Normal), ("メ", Normal)][..])],
            &[(0, 1, 1)],
        )
    }

    #[test]
    fn accent_mismatch_when_h_to_l_over_rising_pitch() {
        let notes = vec![note(0, Weak, 60), note(1, Weak, 64)];
        let p = align(&phrase_of(notes), &accent_line(), &AlignOptions::default());
        assert!(p.steps[1].events.accent_mismatch);
        assert_eq!(p.cost.accent_mismatch, 0.3);
    }

    #[test]
    fn no_accent_mismatch_for_equal_or_matching_pitch() {
        for second in [60, 55] {
            let notes = vec![note(0, Weak, 60), note(1, Weak, second)];
            let p = align(&phrase_of(notes), &accent_line(), &AlignOptions::default());
            assert!(!p.steps[1].events.accent_mismatch);
        }
    }

    #[test]
    fn hold_on_melisma_candidate_costs_melisma() {
        let mut notes = weak_notes(2);
        if let Some(n) = notes.get_mut(1) {
            n.melisma_candidate = true;
        }
        let p = align(
            &phrase_of(notes),
            &plain_line(&["ア"]),
            &AlignOptions::default(),
        );
        assert_eq!(kinds(&p), vec![Kind::Sing, Kind::Hold]);
        assert_eq!(p.cost.melisma, 0.5);
        assert_eq!(p.cost.melisma_forced, 0.0);
    }

    #[test]
    fn empty_inputs_do_not_panic() {
        let opts = AlignOptions::default();
        let none = plain_line(&[]);
        assert!(align(&phrase_of(vec![]), &none, &opts).steps.is_empty());
        let p = align(&phrase_of(weak_notes(2)), &none, &opts);
        assert_eq!(kinds(&p), vec![Kind::Rest, Kind::Rest]);
        let p = align(&phrase_of(vec![]), &plain_line(&["ア", "イ"]), &opts);
        assert_eq!(kinds(&p), vec![Kind::Drop, Kind::Drop]);
    }

    #[test]
    fn same_input_gives_same_path() {
        let notes = weak_notes(5);
        let line = plain_line(&["ア", "イ"]);
        let opts = AlignOptions::default();
        let a = align(&phrase_of(notes.clone()), &line, &opts);
        let b = align(&phrase_of(notes), &line, &opts);
        assert_eq!(a, b);
    }

    #[test]
    fn table_size_limit_is_inclusive_and_overflow_safe() {
        assert!(fits(999, 999));
        assert!(!fits(1000, 999));
        assert!(fits(0, 0));
        assert!(!fits(usize::MAX, 1));
    }
}
