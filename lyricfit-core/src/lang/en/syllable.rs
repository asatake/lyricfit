//! 綴りの音節区切り。辞書が教える音節数に合わせて、表層を同じ数の断片に分ける。
//!
//! 発音と綴りの対応は取らず、母音字の連なりを核にした近似で区切る。
//! 結果の断片を連結すると、必ず元の表層に戻る。

/// 母音字の連なり（`[start, end)`、正規化後の文字位置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Group {
    start: usize,
    end: usize,
    /// 語末の発音されない e（`hope` の e など）。音節数に数えない
    silent: bool,
}

fn is_vowel_letter(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

/// 綴りの比較用に、小文字の半角にそろえる。文字数は変えない。
pub(crate) fn normalize(c: char) -> char {
    let half = match c {
        'Ａ'..='Ｚ' => char::from_u32(c as u32 - 'Ａ' as u32 + 'a' as u32).unwrap_or(c),
        'ａ'..='ｚ' => char::from_u32(c as u32 - 'ａ' as u32 + 'a' as u32).unwrap_or(c),
        '’' => '\'',
        _ => c,
    };
    half.to_ascii_lowercase()
}

/// `'s` で終わる語は、`'s` を除いた部分で音節を数える。
fn core_len(word: &[char]) -> usize {
    match word {
        [.., '\'', 's'] if word.len() > 3 => word.len() - 2,
        _ => word.len(),
    }
}

/// `chars[i]` が母音として働くか。語頭の y、母音の直前の y、q の直後の u は子音。
fn is_vowel_at(chars: &[char], i: usize) -> bool {
    let Some(&c) = chars.get(i) else {
        return false;
    };
    if !is_vowel_letter(c) {
        return false;
    }
    let next_is_vowel = chars
        .get(i + 1)
        .is_some_and(|&n| is_vowel_letter(n) && n != 'y');
    match c {
        'y' => i != 0 && !next_is_vowel,
        'u' => !(i > 0 && chars.get(i - 1) == Some(&'q')),
        _ => true,
    }
}

fn find_groups(chars: &[char]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_vowel_at(chars, i) {
            i += 1;
            continue;
        }
        let start = i;
        while is_vowel_at(chars, i) {
            i += 1;
        }
        groups.push(Group {
            start,
            end: i,
            silent: false,
        });
    }
    mark_silent(chars, &mut groups);
    groups
}

/// 語末の発音されない e（`-e`、`-es`、`-ed`）に印を付ける。`table` のような子音 + `le` は音節にする。
fn mark_silent(chars: &[char], groups: &mut [Group]) {
    if groups.len() < 2 {
        return;
    }
    let Some(last) = groups.last_mut() else {
        return;
    };
    if last.end - last.start != 1 || chars.get(last.start) != Some(&'e') {
        return;
    }
    let before = last
        .start
        .checked_sub(1)
        .and_then(|i| chars.get(i))
        .copied();
    let Some(before) = before else {
        return;
    };
    if is_vowel_letter(before) {
        return;
    }
    let tail = chars.get(last.end..).unwrap_or_default();
    let silent = match tail {
        [] => {
            // 子音 + le は、e が独立した音節になる
            let before2 = last
                .start
                .checked_sub(2)
                .and_then(|i| chars.get(i))
                .copied();
            !(before == 'l' && before2.is_some_and(|c| !is_vowel_letter(c) && c != '\''))
        }
        ['s'] => !matches!(before, 's' | 'x' | 'z' | 'c' | 'g' | 'h' | 'j'),
        ['d'] => !matches!(before, 't' | 'd'),
        _ => false,
    };
    last.silent = silent;
}

/// 音節数の推定。母音字の連なりを数える。文字があれば最低 1。
pub(crate) fn estimate_count(word: &[char]) -> usize {
    let chars: Vec<char> = word.iter().map(|&c| normalize(c)).collect();
    let core = chars.get(..core_len(&chars)).unwrap_or(&chars);
    let count = find_groups(core).iter().filter(|g| !g.silent).count();
    if count == 0 && chars.iter().any(|c| c.is_alphabetic()) {
        1
    } else {
        count
    }
}

const DIGRAPHS_WITH_NEXT: &[[char; 2]] = &[
    ['c', 'h'],
    ['s', 'h'],
    ['t', 'h'],
    ['p', 'h'],
    ['w', 'h'],
    ['g', 'h'],
    ['q', 'u'],
];

const DIGRAPHS_WITH_PREV: &[[char; 2]] = &[['c', 'k'], ['n', 'g']];

/// 閉じ気味に読む子音 + l / r。次の音節の頭に寄せる。
fn is_onset_pair(a: char, b: char) -> bool {
    matches!(a, 'p' | 'b' | 't' | 'd' | 'k' | 'c' | 'g' | 'f') && matches!(b, 'l' | 'r')
}

/// 母音字の連なり 2 つの間の子音（`gap`）のどこで区切るか。`gap_start` は子音の開始位置。
fn cut_in_gap(chars: &[char], gap_start: usize, gap_end: usize) -> usize {
    let len = gap_end - gap_start;
    if len <= 1 {
        return gap_start;
    }
    let first = chars.get(gap_start).copied().unwrap_or(' ');
    let second = chars.get(gap_start + 1).copied().unwrap_or(' ');
    if DIGRAPHS_WITH_NEXT.contains(&[first, second]) {
        return gap_start;
    }
    if DIGRAPHS_WITH_PREV.contains(&[first, second]) {
        return gap_start + 2;
    }
    if len == 2 && is_onset_pair(first, second) {
        return gap_start;
    }
    gap_start + 1
}

/// 表層（元の文字）を `count` 個の断片に分ける。断片の連結は表層に一致する。
///
/// 文字数が `count` 以上なら、空の断片は作らない。足りないときは、先頭に全体を置き、残りは空にする。
pub(crate) fn split(word: &[char], count: usize) -> Vec<String> {
    let total = word.len();
    if count == 0 {
        return Vec::new();
    }
    let chars: Vec<char> = word.iter().map(|&c| normalize(c)).collect();
    let core = chars.get(..core_len(&chars)).unwrap_or(&chars);
    let mut groups = find_groups(core);

    adjust_groups(&mut groups, count);

    let mut cuts: Vec<usize> = groups
        .windows(2)
        .filter_map(|pair| {
            let (a, b) = (pair.first()?, pair.get(1)?);
            Some(cut_in_gap(core, a.end, b.start))
        })
        .collect();
    cuts.retain(|&c| c > 0 && c < total);
    cuts.dedup();

    fill_cuts(&mut cuts, total, count);

    if cuts.len() + 1 != count {
        let mut out = vec![String::new(); count];
        if let Some(first) = out.first_mut() {
            *first = word.iter().collect();
        }
        return out;
    }
    let mut pieces = Vec::with_capacity(count);
    let mut from = 0;
    for &cut in cuts.iter().chain(std::iter::once(&total)) {
        pieces.push(word.get(from..cut).unwrap_or_default().iter().collect());
        from = cut;
    }
    pieces
}

/// 有効な（無音でない）母音グループの数を `count` に合わせる。
fn adjust_groups(groups: &mut Vec<Group>, count: usize) {
    // 多すぎるときは、子音の間隔が最も狭い隣り合う 2 つを 1 つにまとめる
    loop {
        let active: Vec<usize> = (0..groups.len())
            .filter(|&i| groups.get(i).is_some_and(|g| !g.silent))
            .collect();
        if active.len() <= count {
            break;
        }
        let best = active
            .windows(2)
            .filter_map(|w| {
                let (a, b) = (groups.get(*w.first()?)?, groups.get(*w.get(1)?)?);
                Some((b.start - a.end, *w.first()?, *w.get(1)?))
            })
            .min_by_key(|&(gap, first, _)| (gap, first));
        let Some((_, a, b)) = best else {
            break;
        };
        let end = groups.get(b).map_or(0, |g| g.end);
        if let Some(g) = groups.get_mut(a) {
            g.end = end;
        }
        groups.remove(b);
    }

    // 足りないときは、無音と見なした e を音節に戻し、次に母音字の連なりを割る
    while groups.iter().filter(|g| !g.silent).count() < count {
        if let Some(g) = groups.iter_mut().rev().find(|g| g.silent) {
            g.silent = false;
            continue;
        }
        let widest = groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.end - g.start >= 2)
            .max_by_key(|(i, g)| (g.end - g.start, *i))
            .map(|(i, _)| i);
        let Some(i) = widest else {
            break;
        };
        let Some(g) = groups.get(i).copied() else {
            break;
        };
        let mid = g.start + (g.end - g.start) / 2;
        groups.splice(
            i..=i,
            [
                Group {
                    start: g.start,
                    end: mid,
                    silent: false,
                },
                Group {
                    start: mid,
                    end: g.end,
                    silent: false,
                },
            ],
        );
    }
    groups.retain(|g| !g.silent);
}

/// 切れ目が足りないとき、最も長い断片を半分に割って補う。
fn fill_cuts(cuts: &mut Vec<usize>, total: usize, count: usize) {
    while cuts.len() + 1 < count {
        let mut bounds = vec![0];
        bounds.extend(cuts.iter().copied());
        bounds.push(total);
        let widest = bounds
            .windows(2)
            .filter_map(|w| Some((*w.first()?, *w.get(1)?)))
            .filter(|(a, b)| b - a >= 2)
            .max_by_key(|&(a, b)| (b - a, std::cmp::Reverse(a)));
        let Some((a, b)) = widest else {
            return;
        };
        cuts.push(a + (b - a) / 2);
        cuts.sort_unstable();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn pieces(word: &str, count: usize) -> Vec<String> {
        split(&chars(word), count)
    }

    #[test]
    fn splits_at_consonant_boundaries() {
        assert_eq!(pieces("happy", 2), ["hap", "py"]);
        assert_eq!(pieces("about", 2), ["a", "bout"]);
        assert_eq!(pieces("twinkle", 2), ["twin", "kle"]);
        assert_eq!(pieces("little", 2), ["lit", "tle"]);
        assert_eq!(pieces("every", 3), ["e", "ve", "ry"]);
    }

    #[test]
    fn digraphs_are_kept_together() {
        assert_eq!(pieces("mother", 2), ["mo", "ther"]);
        assert_eq!(pieces("picking", 2), ["pick", "ing"]);
        assert_eq!(pieces("singer", 2), ["sing", "er"]);
    }

    #[test]
    fn silent_e_is_dropped_unless_the_count_needs_it() {
        assert_eq!(pieces("hope", 1), ["hope"]);
        assert_eq!(pieces("fire", 1), ["fire"]);
        assert_eq!(pieces("fire", 2), ["fi", "re"]);
    }

    #[test]
    fn case_and_apostrophes_are_preserved() {
        assert_eq!(pieces("HAPPY", 2), ["HAP", "PY"]);
        assert_eq!(pieces("don't", 1), ["don't"]);
        assert_eq!(pieces("love's", 1), ["love's"]);
    }

    #[test]
    fn too_few_letters_fall_back_to_the_whole_word_first() {
        assert_eq!(pieces("a", 2), ["a", ""]);
        assert_eq!(pieces("hmm", 1), ["hmm"]);
    }

    #[test]
    fn extra_pieces_come_from_splitting_long_runs() {
        assert_eq!(pieces("piano", 3), ["pi", "a", "no"]);
        assert!(pieces("rhythm", 2).iter().all(|p| !p.is_empty()));
    }

    #[test]
    fn estimate_counts_vowel_groups() {
        let cases = [
            ("zorblax", 2),
            ("dj", 1),
            ("hmm", 1),
            ("hope", 1),
            ("table", 2),
            ("loved", 1),
            ("wanted", 2),
            ("yes", 1),
            ("lyric", 2),
            ("love's", 1),
        ];
        for (word, expected) in cases {
            assert_eq!(estimate_count(&chars(word)), expected, "{word}");
        }
    }

    #[test]
    fn normalize_maps_fullwidth_and_curly_apostrophe() {
        assert_eq!(normalize('Ａ'), 'a');
        assert_eq!(normalize('ｚ'), 'z');
        assert_eq!(normalize('Q'), 'q');
        assert_eq!(normalize('’'), '\'');
    }
}
