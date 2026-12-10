//! アクセント型から、歌う単位ごとの高低（H/L）を求める。

use crate::lang::LyricLine;

/// 高低。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Low,
    High,
}

/// 歌う単位ごとに、所属するアクセント句の番号と高低を返す。アクセント句に入らない単位は `None`。
pub(crate) fn unit_pitch_levels(line: &LyricLine) -> Vec<Option<(u32, Level)>> {
    let mut out = vec![None; line.units.len()];
    for (phrase_idx, ap) in line.accent_phrases.iter().enumerate() {
        let Ok(phrase_idx) = u32::try_from(phrase_idx) else {
            break;
        };
        let (Some(first), Some(last)) = (
            line.words.get(ap.words.start as usize),
            ap.words
                .end
                .checked_sub(1)
                .and_then(|e| line.words.get(e as usize)),
        ) else {
            continue;
        };
        let (start, end) = (first.units.start as usize, last.units.end as usize);
        if start >= end {
            continue;
        }
        let m = end - start;
        let accent = usize::from(ap.accent);
        for k in 0..m {
            let high = if accent == 1 {
                k == 0
            } else {
                k >= 1 && (accent == 0 || accent >= m || k < accent)
            };
            let level = if high { Level::High } else { Level::Low };
            if let Some(slot) = out.get_mut(start + k) {
                *slot = Some((phrase_idx, level));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::testutil::line_of;
    use crate::lang::UnitKind::Normal;
    use crate::lang::WordClass::Content;

    fn pattern(accent: u8, m: usize) -> String {
        let units: Vec<(&str, _)> = vec![("ア", Normal); m];
        let l = line_of(&[("x", Content, &units[..])], &[(0, 1, accent)]);
        unit_pitch_levels(&l)
            .iter()
            .map(|v| match v {
                Some((_, Level::High)) => 'H',
                Some((_, Level::Low)) => 'L',
                None => '-',
            })
            .collect()
    }

    #[test]
    fn type0_is_low_then_high() {
        assert_eq!(pattern(0, 3), "LHH");
    }

    #[test]
    fn type1_is_high_then_low() {
        assert_eq!(pattern(1, 3), "HLL");
    }

    #[test]
    fn type2_falls_after_second() {
        assert_eq!(pattern(2, 3), "LHL");
        assert_eq!(pattern(2, 5), "LHLLL");
    }

    #[test]
    fn accent_at_or_beyond_length_is_flat() {
        assert_eq!(pattern(3, 3), "LHH");
        assert_eq!(pattern(5, 3), "LHH");
    }

    #[test]
    fn single_unit_phrase_does_not_panic() {
        assert_eq!(pattern(0, 1), "L");
        assert_eq!(pattern(1, 1), "H");
    }
}
