//! 入力文字列とノードの表層を突き合わせて、入力上の文字位置を求める。

use jpreprocess::normalize_text_for_naist_jdic;

use crate::lang::CharSpan;

/// jpreprocess が解析前に行う正規化（全角化、半角カナの濁点の結合など）を済ませた入力。
///
/// 正規化後の各文字に、元の入力上の範囲を持たせる。自前で正規化を再実装すると
/// jpreprocess との差でずれるため、jpreprocess 自身の関数を 1 文字ずつ（濁点は直前の文字と組で）呼ぶ。
pub struct NormalizedText {
    chars: Vec<char>,
    /// `chars` の各文字に対応する、元の入力の `[start, end)`（char 単位）
    origin: Vec<(u32, u32)>,
}

impl NormalizedText {
    pub fn new(input: &[char]) -> Self {
        let mut chars: Vec<char> = Vec::with_capacity(input.len());
        let mut origin: Vec<(u32, u32)> = Vec::with_capacity(input.len());
        for (i, &c) in input.iter().enumerate() {
            let at = to_u32(i);
            let single = normalize_text_for_naist_jdic(&c.to_string());
            if single.is_empty() {
                // 単独だと消える文字（濁点・半濁点）は、直前の文字に結合される
                let Some(prev) = i.checked_sub(1).and_then(|p| input.get(p)) else {
                    continue;
                };
                let pair = normalize_text_for_naist_jdic(&format!("{prev}{c}"));
                if let (Some(last), Some(end)) = (chars.last_mut(), origin.last_mut()) {
                    let mut combined = pair.chars();
                    if let (Some(ch), None) = (combined.next(), combined.next()) {
                        *last = ch;
                    }
                    end.1 = at + 1;
                }
                continue;
            }
            for ch in single.chars() {
                chars.push(ch);
                origin.push((at, at + 1));
            }
        }
        Self { chars, origin }
    }

    /// `pos` から `surface` が始まるか。
    pub fn matches_at(&self, pos: usize, surface: &[char]) -> bool {
        !surface.is_empty()
            && self
                .chars
                .get(pos..pos + surface.len())
                .is_some_and(|window| window == surface)
    }

    /// `from` 以降で最初に `surface` が現れる位置。
    pub fn find_from(&self, from: usize, surface: &[char]) -> Option<usize> {
        if surface.is_empty() {
            return None;
        }
        (from..self.chars.len()).find(|&pos| self.matches_at(pos, surface))
    }

    /// `[from, to)` が数字と桁区切りだけか。数字が読みに変わった語の直前に読み飛ばす範囲の判定に使う。
    pub fn is_number_gap(&self, from: usize, to: usize) -> bool {
        self.chars
            .get(from..to)
            .is_some_and(|gap| gap.iter().all(|&c| is_digit(c) || is_separator(c)))
    }

    /// 正規化後の `[start, end)` に対応する、元の入力上の範囲。
    pub fn span(&self, start: usize, end: usize) -> Option<CharSpan> {
        if start >= end {
            return None;
        }
        let first = self.origin.get(start)?;
        let last = self.origin.get(end - 1)?;
        Some(CharSpan {
            start: first.0,
            end: last.1,
        })
    }
}

fn to_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// 数字（半角・全角）か。
pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

/// 桁区切りに使われる文字か。
fn is_separator(c: char) -> bool {
    matches!(c, ',' | '，' | '.' | '．')
}

/// 英字（半角・全角）か。
pub fn is_latin_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || ('Ａ'..='Ｚ').contains(&c) || ('ａ'..='ｚ').contains(&c)
}

/// 入力から、数字の連なり（桁区切りの `,` `.` を含む）を探す。
pub fn digit_runs(input: &[char]) -> Vec<CharSpan> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < input.len() {
        if !is_digit(input[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < input.len() {
            let is_group_separator =
                is_separator(input[i]) && input.get(i + 1).copied().is_some_and(is_digit);
            if is_digit(input[i]) || is_group_separator {
                i += 1;
            } else {
                break;
            }
        }
        runs.push(CharSpan {
            start: to_u32(start),
            end: to_u32(i),
        });
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn ascii_is_mapped_to_fullwidth_one_to_one() {
        let text = NormalizedText::new(&chars("A1b"));
        assert_eq!(text.chars.len(), 3);
        assert!(text.matches_at(0, &chars("Ａ１ｂ")));
        assert_eq!(text.span(1, 2), Some(CharSpan { start: 1, end: 2 }));
    }

    #[test]
    fn halfwidth_voiced_mark_extends_the_previous_char() {
        let text = NormalizedText::new(&chars("ｶﾞx"));
        assert_eq!(text.chars.len(), 2);
        assert!(text.matches_at(0, &chars("ガ")));
        assert_eq!(text.span(0, 1), Some(CharSpan { start: 0, end: 2 }));
        assert_eq!(text.span(1, 2), Some(CharSpan { start: 2, end: 3 }));
    }

    #[test]
    fn find_from_skips_unmatched_chars() {
        let text = NormalizedText::new(&chars("３時"));
        assert_eq!(text.find_from(0, &chars("時")), Some(1));
        assert_eq!(text.find_from(0, &chars("三")), None);
    }

    #[test]
    fn digit_runs_include_thousands_separators() {
        let runs = digit_runs(&chars("1,000円と3時"));
        assert_eq!(
            runs,
            vec![CharSpan { start: 0, end: 5 }, CharSpan { start: 7, end: 8 }]
        );
    }
}
