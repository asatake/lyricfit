//! CMUdict の読み込みと、音素列の音節分割。

use std::collections::HashMap;

use crate::lang::Stress;

const DICTIONARY: &str = include_str!("../../../dict/cmudict/cmudict.dict");

/// 単語から、発音（音素の空白区切り）の一覧への対応。発音は辞書のファイル順。
pub(crate) struct Dictionary {
    entries: HashMap<&'static str, Vec<&'static str>>,
}

impl Dictionary {
    pub(crate) fn embedded() -> Self {
        Self::parse(DICTIONARY)
    }

    fn parse(source: &'static str) -> Self {
        let mut entries: HashMap<&'static str, Vec<&'static str>> =
            HashMap::with_capacity(source.len() / 24);
        for raw in source.lines() {
            let body = raw.split_once('#').map_or(raw, |(head, _)| head).trim();
            let Some((word, phones)) = body.split_once(char::is_whitespace) else {
                continue;
            };
            // 別の発音の見出しは `word(2)` の形
            let word = match word.strip_suffix(')').and_then(|w| w.rsplit_once('(')) {
                Some((base, _)) => base,
                None => word,
            };
            let phones = phones.trim();
            if word.is_empty() || phones.is_empty() {
                continue;
            }
            entries.entry(word).or_default().push(phones);
        }
        Self { entries }
    }

    pub(crate) fn pronunciations(&self, word: &str) -> Option<&[&'static str]> {
        self.entries.get(word).map(Vec::as_slice)
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&&'static str, &Vec<&'static str>)> {
        self.entries.iter()
    }
}

/// 1 音節分の音素。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PhoneSyllable<'a> {
    pub phones: Vec<&'a str>,
    /// 母音を持たない語（`hmm` など）では None
    pub stress: Option<Stress>,
}

/// 音素が母音か（末尾が強勢の数字）。
fn vowel_stress(phone: &str) -> Option<Stress> {
    match phone.chars().last()? {
        '1' => Some(Stress::Primary),
        '2' => Some(Stress::Secondary),
        c if c.is_ascii_digit() => Some(Stress::Unstressed),
        _ => None,
    }
}

/// 音節頭になれる子音の並び。NG は単独で音節頭にならない。
const ONSET_PAIRS: &[[&str; 2]] = &[
    ["P", "R"],
    ["P", "L"],
    ["B", "R"],
    ["B", "L"],
    ["T", "R"],
    ["T", "W"],
    ["D", "R"],
    ["D", "W"],
    ["K", "R"],
    ["K", "L"],
    ["K", "W"],
    ["G", "R"],
    ["G", "L"],
    ["G", "W"],
    ["F", "R"],
    ["F", "L"],
    ["TH", "R"],
    ["TH", "W"],
    ["SH", "R"],
    ["SH", "W"],
    ["HH", "W"],
    ["S", "P"],
    ["S", "T"],
    ["S", "K"],
    ["S", "M"],
    ["S", "N"],
    ["S", "L"],
    ["S", "W"],
    ["S", "F"],
    ["P", "Y"],
    ["B", "Y"],
    ["T", "Y"],
    ["D", "Y"],
    ["K", "Y"],
    ["G", "Y"],
    ["F", "Y"],
    ["V", "Y"],
    ["M", "Y"],
    ["N", "Y"],
    ["L", "Y"],
    ["S", "Y"],
    ["Z", "Y"],
    ["TH", "Y"],
    ["HH", "Y"],
];

const ONSET_TRIPLES: &[[&str; 3]] = &[
    ["S", "T", "R"],
    ["S", "P", "R"],
    ["S", "K", "R"],
    ["S", "P", "L"],
    ["S", "K", "L"],
    ["S", "K", "W"],
    ["S", "P", "Y"],
    ["S", "T", "Y"],
    ["S", "K", "Y"],
];

fn is_legal_onset(cluster: &[&str]) -> bool {
    match cluster {
        [single] => *single != "NG",
        [a, b] => ONSET_PAIRS.iter().any(|p| p[0] == *a && p[1] == *b),
        [a, b, c] => ONSET_TRIPLES
            .iter()
            .any(|p| p[0] == *a && p[1] == *b && p[2] == *c),
        _ => false,
    }
}

/// 音素列を音節に分ける。母音を核とし、母音間の子音は最大オンセットで次の音節に寄せる。
///
/// 母音がない語は、全体を 1 音節として返す。
pub(crate) fn syllabify<'a>(phones: &[&'a str]) -> Vec<PhoneSyllable<'a>> {
    let vowels: Vec<usize> = phones
        .iter()
        .enumerate()
        .filter(|(_, p)| vowel_stress(p).is_some())
        .map(|(i, _)| i)
        .collect();
    if vowels.is_empty() {
        return if phones.is_empty() {
            Vec::new()
        } else {
            vec![PhoneSyllable {
                phones: phones.to_vec(),
                stress: None,
            }]
        };
    }

    // 各音節の開始位置。先頭は 0 に固定し、語末の子音は最後の音節に残す
    let mut starts = vec![0usize];
    for pair in vowels.windows(2) {
        let (Some(&prev), Some(&next)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let cluster = phones.get(prev + 1..next).unwrap_or_default();
        let onset_len = (1..=cluster.len().min(3))
            .rev()
            .find(|&n| cluster.get(cluster.len() - n..).is_some_and(is_legal_onset))
            .unwrap_or(0);
        starts.push(next - onset_len);
    }

    let mut out = Vec::with_capacity(vowels.len());
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(phones.len());
        out.push(PhoneSyllable {
            phones: phones.get(start..end).unwrap_or_default().to_vec(),
            stress: vowels
                .get(k)
                .and_then(|&v| phones.get(v))
                .and_then(|p| vowel_stress(p)),
        });
    }
    out
}

/// 音素列の音節数。母音がなければ（音素があれば）1。
pub(crate) fn syllable_count(phones: &[&str]) -> usize {
    let vowels = phones.iter().filter(|p| vowel_stress(p).is_some()).count();
    if vowels == 0 && !phones.is_empty() {
        1
    } else {
        vowels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(phones: &str) -> Vec<Vec<&str>> {
        let p: Vec<&str> = phones.split_whitespace().collect();
        syllabify(&p).into_iter().map(|s| s.phones).collect()
    }

    #[test]
    fn parse_collects_variants_in_file_order_and_strips_comments() {
        let dict = Dictionary::parse("a AH0 # note\nb(2) B IY1\nb B IY2\nb(3) B IH0\n\n");
        assert_eq!(dict.pronunciations("a"), Some(&["AH0"][..]));
        assert_eq!(
            dict.pronunciations("b"),
            Some(&["B IY1", "B IY2", "B IH0"][..])
        );
        assert_eq!(dict.pronunciations("c"), None);
    }

    #[test]
    fn single_intervocalic_consonant_goes_to_the_next_syllable() {
        assert_eq!(split("HH AE1 P IY0"), [vec!["HH", "AE1"], vec!["P", "IY0"]]);
        assert_eq!(split("AH0 B AW1 T"), [vec!["AH0"], vec!["B", "AW1", "T"]]);
    }

    #[test]
    fn maximal_onset_takes_the_longest_legal_cluster() {
        assert_eq!(
            split("EH1 K S T R AH0"),
            [vec!["EH1", "K"], vec!["S", "T", "R", "AH0"]]
        );
    }

    #[test]
    fn illegal_onset_stays_in_the_coda() {
        // NG は音節頭にならない
        assert_eq!(split("S IH1 NG ER0"), [vec!["S", "IH1", "NG"], vec!["ER0"]]);
        // L T は音節頭にならず、T だけが次の音節に移る
        assert_eq!(split("AO1 L T ER0"), [vec!["AO1", "L"], vec!["T", "ER0"]]);
    }

    #[test]
    fn stress_comes_from_the_vowel_digit() {
        let p = ["EH1", "V", "ER0", "IY2"];
        let stresses: Vec<_> = syllabify(&p).iter().map(|s| s.stress).collect();
        assert_eq!(
            stresses,
            [
                Some(Stress::Primary),
                Some(Stress::Unstressed),
                Some(Stress::Secondary)
            ]
        );
    }

    #[test]
    fn word_without_a_vowel_is_one_syllable() {
        assert_eq!(split("HH M"), [vec!["HH", "M"]]);
        assert_eq!(syllable_count(&["HH", "M"]), 1);
        assert_eq!(syllable_count(&[]), 0);
    }
}
