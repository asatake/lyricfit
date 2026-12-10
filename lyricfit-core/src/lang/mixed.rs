//! 日英混在の行を、文字種ごとの区間に分けて解析し、1 つの `LyricLine` にまとめる。

use super::en::{EnglishAnalyzer, is_apostrophe_between_letters};
use super::ja::JapaneseAnalyzer;
use super::ja::span::is_latin_letter;
use super::{
    AccentPhrase, CharSpan, IndexRange, LangError, Language, LanguageAnalyzer, LineAnalyzer,
    LyricLine, SungUnit, Word,
};

/// 日本語と英語の両方を扱う行の解析器。
///
/// 語の言語は文字種で決める。英字は英語、かな・漢字・日本語の句読点は日本語。
/// 空白・数字・ASCII の記号など文字種で決まらない文字は、行の言語に従う。
pub struct LyricsAnalyzer {
    ja: JapaneseAnalyzer,
    en: EnglishAnalyzer,
}

impl LyricsAnalyzer {
    pub fn new() -> Result<Self, LangError> {
        Ok(Self {
            ja: JapaneseAnalyzer::new()?,
            en: EnglishAnalyzer::new()?,
        })
    }

    fn analyze_run(&self, text: &str, language: Language) -> Result<LyricLine, LangError> {
        match language {
            Language::Ja => self.ja.analyze(text),
            Language::En => self.en.analyze(text),
        }
    }
}

impl LineAnalyzer for LyricsAnalyzer {
    fn analyze_line(&self, text: &str, language: Language) -> Result<LyricLine, LangError> {
        let input: Vec<char> = text.chars().collect();
        let runs = split_runs(&input, language);
        let mut merged = match runs.as_slice() {
            [] => self.analyze_run(text, language)?,
            [only] => self.analyze_run(text, only.language)?,
            _ => {
                let mut merged = empty_line(text, language);
                for run in &runs {
                    let part: String = input
                        .get(run.start..run.end)
                        .unwrap_or_default()
                        .iter()
                        .collect();
                    let analyzed = self.analyze_run(&part, run.language)?;
                    append(&mut merged, analyzed, to_u32(run.start));
                }
                merged
            }
        };
        merged.language = language;
        merged.text = text.to_string();
        Ok(merged)
    }
}

/// 同じ言語で解析する連続した区間（char 位置、`[start, end)`）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    start: usize,
    end: usize,
    language: Language,
}

/// 文字が日本語の文字（かな、漢字、日本語の句読点）か。
fn is_japanese_script(c: char) -> bool {
    matches!(u32::from(c),
        0x3001..=0x30FF
        | 0x31F0..=0x31FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xF900..=0xFAFF
        | 0x20000..=0x2FFFF
        | 0xFF01..=0xFF0F
        | 0xFF1A..=0xFF20
        | 0xFF3B..=0xFF40
        | 0xFF5B..=0xFF9F)
}

/// 文字ごとの言語。文字種で決まらない文字は `None`。
fn script_of(input: &[char], i: usize) -> Option<Language> {
    let c = *input.get(i)?;
    if is_latin_letter(c) || is_apostrophe_between_letters(input, i) {
        Some(Language::En)
    } else if is_japanese_script(c) {
        Some(Language::Ja)
    } else {
        None
    }
}

fn split_runs(input: &[char], line_language: Language) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for i in 0..input.len() {
        let language = script_of(input, i).unwrap_or(line_language);
        match runs.last_mut() {
            Some(last) if last.language == language => last.end = i + 1,
            _ => runs.push(Run {
                start: i,
                end: i + 1,
                language,
            }),
        }
    }
    runs
}

fn empty_line(text: &str, language: Language) -> LyricLine {
    LyricLine {
        language,
        text: text.to_string(),
        words: Vec::new(),
        units: Vec::new(),
        accent_phrases: Vec::new(),
        warnings: Vec::new(),
    }
}

/// 区間の解析結果を、位置と添字をずらして行の末尾に足す。
fn append(line: &mut LyricLine, part: LyricLine, char_offset: u32) {
    let word_offset = to_u32(line.words.len());
    let unit_offset = to_u32(line.units.len());

    line.words.extend(part.words.into_iter().map(|w| Word {
        span: w.span.map(|s| shift_span(s, char_offset)),
        units: IndexRange {
            start: w.units.start + unit_offset,
            end: w.units.end + unit_offset,
        },
        ..w
    }));
    line.units.extend(part.units.into_iter().map(|u| SungUnit {
        word: u.word + word_offset,
        ..u
    }));
    line.accent_phrases
        .extend(part.accent_phrases.into_iter().map(|p| AccentPhrase {
            words: IndexRange {
                start: p.words.start + word_offset,
                end: p.words.end + word_offset,
            },
            ..p
        }));
    line.warnings.extend(part.warnings.into_iter().map(|mut w| {
        w.span = w.span.map(|s| shift_span(s, char_offset));
        w
    }));
}

fn shift_span(span: CharSpan, offset: u32) -> CharSpan {
    CharSpan {
        start: span.start + offset,
        end: span.end + offset,
    }
}

fn to_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::lang::{LangWarningCode, UnitKind, WordClass};

    fn analyzer() -> &'static LyricsAnalyzer {
        static ANALYZER: OnceLock<LyricsAnalyzer> = OnceLock::new();
        ANALYZER.get_or_init(|| LyricsAnalyzer::new().expect("辞書を読み込めること"))
    }

    fn analyze(text: &str, language: Language) -> LyricLine {
        analyzer()
            .analyze_line(text, language)
            .expect("解析できること")
    }

    fn runs_of(text: &str, language: Language) -> Vec<(usize, usize, Language)> {
        let input: Vec<char> = text.chars().collect();
        split_runs(&input, language)
            .into_iter()
            .map(|r| (r.start, r.end, r.language))
            .collect()
    }

    /// 行の構造が満たすべき不変条件。
    fn assert_invariants(line: &LyricLine) {
        let input: Vec<char> = line.text.chars().collect();
        let mut next_unit = 0u32;
        for (wi, word) in line.words.iter().enumerate() {
            assert_eq!(word.units.start, next_unit, "語 {wi} の単位が連続すること");
            assert!(word.units.end >= word.units.start);
            next_unit = word.units.end;
            for ui in word.units.start..word.units.end {
                let unit = &line.units[ui as usize];
                assert_eq!(unit.word as usize, wi, "単位 {ui} が語 {wi} を指すこと");
            }
            if let Some(span) = word.span {
                let sliced: String = input[span.start as usize..span.end as usize]
                    .iter()
                    .collect();
                assert_eq!(sliced, word.surface, "語 {wi} の位置が表層に戻ること");
            }
        }
        assert_eq!(next_unit as usize, line.units.len(), "単位をすべて覆うこと");
        for unit in &line.units {
            let word = &line.words[unit.word as usize];
            assert!(word.units.start <= word.units.end);
        }
        for phrase in &line.accent_phrases {
            assert!(phrase.words.start < phrase.words.end);
            assert!(phrase.words.end as usize <= line.words.len());
            for wi in phrase.words.start..phrase.words.end {
                assert_eq!(line.words[wi as usize].lang, Language::Ja);
            }
        }
        for warning in &line.warnings {
            if let Some(span) = warning.span {
                assert!(span.start < span.end && span.end as usize <= input.len());
            }
        }
    }

    #[test]
    fn runs_follow_script_and_neutral_chars_follow_the_line_language() {
        use Language::{En, Ja};
        assert_eq!(
            runs_of("君のHeartに", Ja),
            [(0, 2, Ja), (2, 7, En), (7, 8, Ja)]
        );
        // 空白は行の言語に従う
        assert_eq!(runs_of("A 恋", En), [(0, 2, En), (2, 3, Ja)]);
        assert_eq!(runs_of("A 恋", Ja), [(0, 1, En), (1, 3, Ja)]);
        // アポストロフィは英字に挟まれたときだけ英語の一部
        assert_eq!(runs_of("don't", Ja), [(0, 5, En)]);
        assert_eq!(runs_of("'a'", Ja), [(0, 1, Ja), (1, 2, En), (2, 3, Ja)]);
        assert_eq!(runs_of("", Ja), []);
    }

    #[test]
    fn single_language_line_is_analyzed_in_one_call() {
        let line = analyze("happy day", Language::En);
        assert_eq!(line.language, Language::En);
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.units.len(), 3);
        assert_invariants(&line);

        let line = analyze("橋を渡る", Language::Ja);
        assert_eq!(line.language, Language::Ja);
        assert_eq!(line.accent_phrases.len(), 2);
        assert_invariants(&line);
    }

    #[test]
    fn english_word_inside_a_japanese_line() {
        let text = "君のHeartに火をつけて";
        let line = analyze(text, Language::Ja);
        assert_eq!(line.language, Language::Ja);
        assert_eq!(line.text, text);
        assert_invariants(&line);

        let heart = line
            .words
            .iter()
            .find(|w| w.surface == "Heart")
            .expect("Heart が語になること");
        assert_eq!(heart.lang, Language::En);
        assert_eq!(heart.units.end - heart.units.start, 1);
        assert_eq!(heart.span, Some(CharSpan { start: 2, end: 7 }));
        let unit = &line.units[heart.units.start as usize];
        assert_eq!(unit.kind, UnitKind::Syllable);
        assert!(!unit.phonemes.is_empty());

        // 英語の直後の「に」が助詞のままか
        let ni = line
            .words
            .iter()
            .find(|w| w.surface == "に")
            .expect("に が語になること");
        assert_eq!(ni.span, Some(CharSpan { start: 7, end: 8 }));
        assert_eq!(ni.class, WordClass::Particle, "{ni:?}");
    }

    #[test]
    fn japanese_word_inside_an_english_line() {
        let line = analyze("I love 東京 so much", Language::En);
        assert_eq!(line.language, Language::En);
        assert_invariants(&line);
        let langs: Vec<(&str, Language)> = line
            .words
            .iter()
            .filter(|w| w.class != WordClass::Symbol)
            .map(|w| (w.surface.as_str(), w.lang))
            .collect();
        assert_eq!(
            langs,
            [
                ("I", Language::En),
                ("love", Language::En),
                ("東京", Language::Ja),
                ("so", Language::En),
                ("much", Language::En),
            ]
        );
    }

    #[test]
    fn invariants_hold_over_mixed_lines() {
        let cases = [
            ("君のHeartに火をつけて", Language::Ja),
            ("Hello、世界 and 夜明け", Language::En),
            ("3時にABCで会おう", Language::Ja),
            ("don't stop 愛してる", Language::En),
            ("ＡＢＣ を歌う, well-known 歌", Language::Ja),
            ("Zorblax が来た", Language::Ja),
            ("、。！ ,.!", Language::Ja),
            ("", Language::En),
        ];
        for (text, language) in cases {
            let line = analyze(text, language);
            assert_eq!(line.text, text);
            assert_eq!(line.language, language);
            assert_invariants(&line);
        }
    }

    #[test]
    fn warnings_keep_positions_in_the_whole_line() {
        let line = analyze("君のZorblaxと3", Language::Ja);
        assert_invariants(&line);
        let estimated = line
            .warnings
            .iter()
            .find(|w| w.code == LangWarningCode::EstimatedSyllables)
            .expect("推定の警告が出ること");
        assert_eq!(estimated.span, Some(CharSpan { start: 2, end: 9 }));
        let number = line
            .warnings
            .iter()
            .find(|w| w.code == LangWarningCode::NumberReading)
            .expect("数字の警告が出ること");
        assert_eq!(number.span, Some(CharSpan { start: 10, end: 11 }));
    }
}
