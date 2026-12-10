//! 英語の言語処理（CMUdict による音節と強勢の取り出し）。

mod cmudict;
mod syllable;

use self::cmudict::{Dictionary, syllabify, syllable_count};
use super::ja::span::{digit_runs, is_latin_letter};
use super::{
    CharSpan, IndexRange, LangError, LangWarning, LangWarningCode, Language, LanguageAnalyzer,
    LyricLine, SungUnit, UnitKind, Word, WordClass,
};

/// 英語の歌詞を、音節・語に分解する。
///
/// 辞書は埋め込みの CMUdict。`new` で 1 度だけ読み込む（約 40 ms）。
pub struct EnglishAnalyzer {
    dict: Dictionary,
}

impl EnglishAnalyzer {
    pub fn new() -> Result<Self, LangError> {
        Ok(Self {
            dict: Dictionary::embedded(),
        })
    }
}

impl LanguageAnalyzer for EnglishAnalyzer {
    fn language(&self) -> Language {
        Language::En
    }

    fn analyze(&self, text: &str) -> Result<LyricLine, LangError> {
        let input: Vec<char> = text.chars().collect();
        let mut words: Vec<Word> = Vec::new();
        let mut units: Vec<SungUnit> = Vec::new();
        let mut warnings: Vec<LangWarning> = Vec::new();

        for span in word_spans(&input) {
            let surface: Vec<char> = input
                .get(span.start as usize..span.end as usize)
                .unwrap_or_default()
                .to_vec();
            self.push_word(&surface, span, &mut words, &mut units, &mut warnings);
        }

        for run in digit_runs(&input) {
            let digits: String = input
                .get(run.start as usize..run.end as usize)
                .unwrap_or_default()
                .iter()
                .collect();
            warnings.push(LangWarning {
                code: LangWarningCode::UnknownWord,
                message: format!(
                    "「{digits}」は英語の読みに変換しません。綴りで書いてください（例: twenty-four）。"
                ),
                span: Some(run),
            });
        }
        warnings.sort_by_key(|w| w.span.map_or(u32::MAX, |s| s.start));

        Ok(LyricLine {
            language: Language::En,
            text: text.to_string(),
            words,
            units,
            accent_phrases: Vec::new(),
            warnings,
        })
    }
}

impl EnglishAnalyzer {
    fn push_word(
        &self,
        surface: &[char],
        span: CharSpan,
        words: &mut Vec<Word>,
        units: &mut Vec<SungUnit>,
        warnings: &mut Vec<LangWarning>,
    ) {
        let word_index = to_u32(words.len());
        let unit_start = units.len();
        let key: String = surface.iter().map(|&c| syllable::normalize(c)).collect();
        let text: String = surface.iter().collect();

        let mut alt_unit_counts = Vec::new();
        match self.dict.pronunciations(&key) {
            Some([first, others @ ..]) => {
                let phones: Vec<&str> = first.split_whitespace().collect();
                let syllables = syllabify(&phones);
                let pieces = syllable::split(surface, syllables.len());
                for (syl, piece) in syllables.into_iter().zip(pieces) {
                    units.push(SungUnit {
                        text: piece,
                        kind: UnitKind::Syllable,
                        word: word_index,
                        voiced: true,
                        stress: syl.stress,
                        phonemes: syl.phones.iter().map(|p| (*p).to_string()).collect(),
                    });
                }
                let primary = units.len() - unit_start;
                for other in others {
                    let phones: Vec<&str> = other.split_whitespace().collect();
                    alt_unit_counts.push(to_u32(syllable_count(&phones)));
                }
                alt_unit_counts.retain(|&c| c as usize != primary);
                alt_unit_counts.sort_unstable();
                alt_unit_counts.dedup();
            }
            _ => {
                let count = syllable::estimate_count(surface);
                for piece in syllable::split(surface, count) {
                    units.push(SungUnit {
                        text: piece,
                        kind: UnitKind::Syllable,
                        word: word_index,
                        voiced: true,
                        stress: None,
                        phonemes: Vec::new(),
                    });
                }
                warnings.push(LangWarning {
                    code: LangWarningCode::EstimatedSyllables,
                    message: format!(
                        "「{text}」は辞書にないため、音節数を {count} と推定しました。綴りや区切りを確かめてください。"
                    ),
                    span: Some(span),
                });
            }
        }

        let reading = units
            .get(unit_start..)
            .unwrap_or_default()
            .iter()
            .map(|u| u.text.as_str())
            .collect::<Vec<_>>()
            .join("-");
        words.push(Word {
            surface: text,
            span: Some(span),
            reading,
            class: WordClass::Content,
            pos: "英単語".to_string(),
            units: IndexRange {
                start: to_u32(unit_start),
                end: to_u32(units.len()),
            },
            lang: Language::En,
            alt_unit_counts,
        });
    }
}

/// 入力から語（英字の連なり。英字に挟まれたアポストロフィを含む）の位置を取り出す。
fn word_spans(input: &[char]) -> Vec<CharSpan> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < input.len() {
        if !input.get(i).copied().is_some_and(is_latin_letter) {
            i += 1;
            continue;
        }
        let start = i;
        while let Some(&c) = input.get(i) {
            if is_latin_letter(c) || is_apostrophe_between_letters(input, i) {
                i += 1;
            } else {
                break;
            }
        }
        spans.push(CharSpan {
            start: to_u32(start),
            end: to_u32(i),
        });
    }
    spans
}

/// `input[i]` が英字に挟まれたアポストロフィか。英語の語の一部として扱う。
pub(crate) fn is_apostrophe_between_letters(input: &[char], i: usize) -> bool {
    input.get(i).is_some_and(|&c| c == '\'' || c == '’')
        && i > 0
        && input.get(i - 1).copied().is_some_and(is_latin_letter)
        && input.get(i + 1).copied().is_some_and(is_latin_letter)
}

fn to_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::lang::Stress;

    pub(crate) fn analyzer() -> &'static EnglishAnalyzer {
        static ANALYZER: OnceLock<EnglishAnalyzer> = OnceLock::new();
        ANALYZER.get_or_init(|| EnglishAnalyzer::new().expect("辞書を読み込めること"))
    }

    fn analyze(text: &str) -> LyricLine {
        analyzer().analyze(text).expect("解析できること")
    }

    fn unit_texts(line: &LyricLine) -> Vec<&str> {
        line.units.iter().map(|u| u.text.as_str()).collect()
    }

    fn stresses(line: &LyricLine) -> Vec<Option<Stress>> {
        line.units.iter().map(|u| u.stress).collect()
    }

    fn phonemes(line: &LyricLine) -> Vec<Vec<&str>> {
        line.units
            .iter()
            .map(|u| u.phonemes.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn about_has_an_unstressed_then_primary_syllable() {
        let line = analyze("about");
        assert_eq!(line.units.len(), 2);
        assert_eq!(
            stresses(&line),
            [Some(Stress::Unstressed), Some(Stress::Primary)]
        );
        assert_eq!(phonemes(&line), [vec!["AH0"], vec!["B", "AW1", "T"]]);
        assert_eq!(unit_texts(&line), ["a", "bout"]);
    }

    #[test]
    fn happy_is_split_into_hap_and_py() {
        let line = analyze("happy");
        assert_eq!(unit_texts(&line), ["hap", "py"]);
        assert_eq!(phonemes(&line), [vec!["HH", "AE1"], vec!["P", "IY0"]]);
        assert_eq!(line.words[0].reading, "hap-py");
        assert_eq!(line.words[0].lang, Language::En);
        assert_eq!(line.language, Language::En);
        assert!(line.units.iter().all(|u| u.kind == UnitKind::Syllable));
    }

    #[test]
    fn alternative_pronunciations_give_alt_unit_counts() {
        let every = analyze("every");
        assert_eq!(every.units.len(), 3);
        assert_eq!(every.words[0].alt_unit_counts, [2]);
        let fire = analyze("fire");
        assert_eq!(fire.units.len(), 2);
        assert_eq!(fire.words[0].alt_unit_counts, [1]);
        let happy = analyze("happy");
        assert!(happy.words[0].alt_unit_counts.is_empty());
    }

    #[test]
    fn maximal_onset_moves_the_cluster_to_the_next_syllable() {
        let line = analyze("extra");
        assert_eq!(
            phonemes(&line),
            [vec!["EH1", "K"], vec!["S", "T", "R", "AH0"]]
        );
    }

    #[test]
    fn apostrophes_are_part_of_the_word() {
        for text in ["don't", "don’t"] {
            let line = analyze(text);
            assert_eq!(line.words.len(), 1, "{text}");
            assert_eq!(line.words[0].surface, text);
            assert_eq!(line.units.len(), 1);
            assert!(line.warnings.is_empty(), "{text}");
        }
    }

    #[test]
    fn lookup_ignores_case_and_width() {
        for text in ["HAPPY", "Happy", "ｈａｐｐｙ"] {
            let line = analyze(text);
            assert_eq!(line.units.len(), 2, "{text}");
            assert_eq!(line.words[0].surface, text);
            assert!(line.warnings.is_empty(), "{text}");
        }
        assert_eq!(unit_texts(&analyze("HAPPY")), ["HAP", "PY"]);
    }

    #[test]
    fn hyphen_and_punctuation_separate_words() {
        let line = analyze("well-known, (so) far!");
        let surfaces: Vec<&str> = line.words.iter().map(|w| w.surface.as_str()).collect();
        assert_eq!(surfaces, ["well", "known", "so", "far"]);
        let spans: Vec<(u32, u32)> = line
            .words
            .iter()
            .filter_map(|w| w.span.map(|s| (s.start, s.end)))
            .collect();
        assert_eq!(spans, [(0, 4), (5, 10), (13, 15), (17, 20)]);
    }

    #[test]
    fn digits_are_reported_and_not_read() {
        let line = analyze("take 24 hours");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.warnings.len(), 1);
        let w = &line.warnings[0];
        assert_eq!(w.code, LangWarningCode::UnknownWord);
        assert_eq!(w.span, Some(CharSpan { start: 5, end: 7 }));
        assert!(w.message.contains("24"));
    }

    #[test]
    fn unknown_word_is_estimated_with_a_warning() {
        let line = analyze("Zorblax");
        assert!(!line.units.is_empty());
        assert_eq!(line.units.len(), 2);
        assert!(line.units.iter().all(|u| u.stress.is_none()));
        assert!(line.units.iter().all(|u| u.phonemes.is_empty()));
        assert_eq!(line.warnings.len(), 1);
        let w = &line.warnings[0];
        assert_eq!(w.code, LangWarningCode::EstimatedSyllables);
        assert_eq!(w.span, Some(CharSpan { start: 0, end: 7 }));
        assert_eq!(
            w.message,
            "「Zorblax」は辞書にないため、音節数を 2 と推定しました。綴りや区切りを確かめてください。"
        );
        let joined: String = unit_texts(&line).concat();
        assert_eq!(joined, "Zorblax");
    }

    #[test]
    fn consonant_only_unknown_word_has_one_unit() {
        let line = analyze("xyzzyq");
        assert!(!line.units.is_empty());
        assert_eq!(analyze("xzqv").units.len(), 1);
    }

    #[test]
    fn empty_and_symbol_only_text_have_no_words() {
        let line = analyze(" ,.! ");
        assert!(line.words.is_empty());
        assert!(line.units.is_empty());
        assert!(line.warnings.is_empty());
    }

    #[test]
    fn language_is_english() {
        assert_eq!(analyzer().language(), Language::En);
    }

    #[test]
    fn every_dictionary_entry_is_syllabified_consistently() {
        let mut checked = 0usize;
        let mut empty_pieces = Vec::new();
        for (word, variants) in analyzer().dict.iter() {
            for (k, variant) in variants.iter().enumerate() {
                let phones: Vec<&str> = variant.split_whitespace().collect();
                let syllables = syllabify(&phones);
                assert_eq!(
                    syllables.len(),
                    syllable_count(&phones),
                    "{word}: {variant}"
                );
                let joined: Vec<&str> = syllables
                    .iter()
                    .flat_map(|s| s.phones.iter().copied())
                    .collect();
                assert_eq!(joined, phones, "{word}: {variant}");
                assert!(syllables.iter().all(|s| !s.phones.is_empty()));

                if k != 0 {
                    continue;
                }
                let is_spelled_word = word.chars().all(|c| c.is_ascii_lowercase() || c == '\'')
                    && word.chars().any(|c| c.is_ascii_lowercase());
                if !is_spelled_word {
                    continue;
                }
                let surface: Vec<char> = word.chars().collect();
                let pieces = syllable::split(&surface, syllables.len());
                assert_eq!(pieces.len(), syllables.len(), "{word}");
                assert_eq!(pieces.concat(), *word);
                if surface.len() >= pieces.len() && pieces.iter().any(String::is_empty) {
                    empty_pieces.push(*word);
                }
                checked += 1;
            }
        }
        assert!(checked > 100_000, "検査した語数: {checked}");
        empty_pieces.sort_unstable();
        assert!(
            empty_pieces.is_empty(),
            "空の断片が出た語: {} 件 {:?}",
            empty_pieces.len(),
            empty_pieces.iter().take(20).collect::<Vec<_>>()
        );
    }
}
