//! 日本語の言語処理（jpreprocess によるモーラ・アクセント句の取り出し）。

pub mod mora;
mod span;

use jpreprocess::{DefaultTokenizer, JPreprocess};
use jpreprocess_core::pos::POS;
use jpreprocess_core::pronunciation::Mora;
use jpreprocess_njd::NJDNode;

use self::span::NormalizedText;
use super::{
    AccentPhrase, CharSpan, IndexRange, LangError, LangWarning, LangWarningCode, Language,
    LanguageAnalyzer, LyricLine, SungUnit, UnitKind, Word, WordClass,
};

/// 日本語の歌詞を、モーラ・語・アクセント句に分解する。
pub struct JapaneseAnalyzer {
    jp: JPreprocess<DefaultTokenizer>,
}

impl JapaneseAnalyzer {
    /// 埋め込み辞書を読み込んで作る。
    pub fn new() -> Result<Self, LangError> {
        let dictionary =
            lyricfit_jdic::load().map_err(|e| LangError::DictionaryLoad(e.to_string()))?;
        Ok(Self {
            jp: JPreprocess::with_dictionaries(dictionary, None),
        })
    }
}

impl LanguageAnalyzer for JapaneseAnalyzer {
    fn language(&self) -> Language {
        Language::Ja
    }

    fn analyze(&self, text: &str) -> Result<LyricLine, LangError> {
        let mut njd = self
            .jp
            .text_to_njd(text)
            .map_err(|e| LangError::Analyze(e.to_string()))?;
        njd.preprocess();

        let input: Vec<char> = text.chars().collect();
        let normalized = NormalizedText::new(&input);
        let mut line = LineBuilder::new(&input, &normalized);
        for node in &njd.nodes {
            line.push_node(node);
        }
        Ok(line.finish(text))
    }
}

/// ノード列から `LyricLine` を組み立てる。
struct LineBuilder<'a> {
    input: &'a [char],
    normalized: &'a NormalizedText,
    /// 次のノードの表層を探し始める、正規化後の位置
    cursor: usize,
    words: Vec<Word>,
    units: Vec<SungUnit>,
    accent_phrases: Vec<AccentPhrase>,
    warnings: Vec<LangWarning>,
}

impl<'a> LineBuilder<'a> {
    fn new(input: &'a [char], normalized: &'a NormalizedText) -> Self {
        Self {
            input,
            normalized,
            cursor: 0,
            words: Vec::new(),
            units: Vec::new(),
            accent_phrases: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn push_node(&mut self, node: &NJDNode) {
        let surface: Vec<char> = node.get_string().chars().collect();
        let span = self.locate(&surface);

        let pron = node.get_pron();
        let moras: Vec<_> = pron
            .moras()
            .iter()
            .filter(|m| mora::is_unit(m.mora_enum))
            .collect();

        if self.try_absorb_into_previous(node, span, &moras) {
            return;
        }

        let word_index = to_u32(self.words.len());
        let unit_start = to_u32(self.units.len());
        for m in &moras {
            let text = mora::unit_text(m.mora_enum);
            self.units.push(SungUnit {
                kind: mora::unit_kind(m.mora_enum),
                text,
                word: word_index,
                voiced: m.is_voiced,
            });
        }
        let unit_end = to_u32(self.units.len());

        let is_symbol_pos = matches!(node.get_pos(), POS::Kigou(_));
        let class = if is_symbol_pos || moras.is_empty() {
            WordClass::Symbol
        } else {
            match node.get_pos() {
                POS::Joshi(_) => WordClass::Particle,
                POS::Jodoushi => WordClass::AuxVerb,
                _ => WordClass::Content,
            }
        };

        let original = span.map(|s| slice_of(self.input, s));
        self.collect_warnings(is_symbol_pos, !moras.is_empty(), span, original.as_deref());

        let reading = if moras.is_empty() {
            String::new()
        } else {
            node.get_read().unwrap_or_default().to_string()
        };
        self.words.push(Word {
            surface: original.unwrap_or_else(|| node.get_string().to_string()),
            span,
            reading,
            class,
            pos: node.get_pos().to_string(),
            units: IndexRange {
                start: unit_start,
                end: unit_end,
            },
        });

        // 記号（モーラ 0）はアクセント句に入れない
        if !moras.is_empty() {
            let starts_phrase =
                node.get_chain_flag() != Some(true) || self.accent_phrases.is_empty();
            if starts_phrase {
                self.accent_phrases.push(AccentPhrase {
                    words: IndexRange {
                        start: word_index,
                        end: word_index + 1,
                    },
                    accent: u8::try_from(pron.accent()).unwrap_or(u8::MAX),
                });
            } else if let Some(phrase) = self.accent_phrases.last_mut() {
                phrase.words.end = word_index + 1;
            }
        }
    }

    /// ノードの表層を入力に当て、入力上の位置を返す。当たらなければ `None`（カーソルは動かさない）。
    ///
    /// 数字は読みに変換されて表層が変わる（`3時` → `三` + `時`）。変換後の語は当たらないが、
    /// 続く語は数字を読み飛ばして当てる。数字以外を読み飛ばすと別の箇所に誤って当たるため、行わない。
    fn locate(&mut self, surface: &[char]) -> Option<CharSpan> {
        let start = if self.normalized.matches_at(self.cursor, surface) {
            self.cursor
        } else {
            let found = self.normalized.find_from(self.cursor, surface)?;
            if !self.normalized.is_number_gap(self.cursor, found) {
                return None;
            }
            found
        };
        let end = start + surface.len();
        self.cursor = end;
        self.normalized.span(start, end)
    }

    fn collect_warnings(
        &mut self,
        is_symbol_pos: bool,
        has_moras: bool,
        span: Option<CharSpan>,
        original: Option<&str>,
    ) {
        let Some(original) = original else {
            return;
        };
        // 辞書にない文字は記号・モーラ 0 になる。入力側が記号や空白でなければ、数えられていない
        if is_symbol_pos && !has_moras && original.chars().any(char::is_alphanumeric) {
            self.warnings.push(LangWarning {
                code: LangWarningCode::UnknownWord,
                message: format!(
                    "「{original}」は辞書にないため、モーラ数を数えられません。かな書きに直してください。"
                ),
                span,
            });
        }
        if has_moras && original.chars().any(span::is_latin_letter) {
            self.warnings.push(LangWarning {
                code: LangWarningCode::LatinReadAsKana,
                message: format!(
                    "「{original}」は英字を片仮名読みしています。英語の処理には対応していないため、読みを確かめてください。"
                ),
                span,
            });
        }
    }

    /// 辞書にないかな列は、語頭の小書き文字（`らっち` + `ょ`）で誤って分割される。
    /// 直前の語の末尾のモーラと結合して、拗音（または小書き母音）に直す。
    fn try_absorb_into_previous(
        &mut self,
        node: &NJDNode,
        span: Option<CharSpan>,
        moras: &[&Mora],
    ) -> bool {
        let [only] = moras else {
            return false;
        };
        let small = mora::unit_text(only.mora_enum);
        if !mora::is_small_kana(&small) {
            return false;
        }
        // 直前の語が単位を持ち、その末尾が全体の末尾であること（記号を挟んでいないこと）
        let Some(prev_word) = self.words.last_mut() else {
            return false;
        };
        if prev_word.units.start == prev_word.units.end
            || prev_word.units.end != to_u32(self.units.len())
        {
            return false;
        }
        let Some(last_unit) = self.units.last_mut() else {
            return false;
        };
        if last_unit.kind != UnitKind::Normal || last_unit.text.chars().count() != 1 {
            return false;
        }

        last_unit.text.push_str(&small);
        last_unit.kind = mora::kind_of_text(&last_unit.text);

        let original = span.map(|s| slice_of(self.input, s));
        prev_word
            .surface
            .push_str(&original.unwrap_or_else(|| node.get_string().to_string()));
        prev_word
            .reading
            .push_str(node.get_read().unwrap_or_default());
        prev_word.span = match (prev_word.span, span) {
            (Some(a), Some(b)) => Some(CharSpan {
                start: a.start,
                end: b.end,
            }),
            (a, None) => a,
            (None, b) => b,
        };
        true
    }

    fn finish(self, text: &str) -> LyricLine {
        let mut warnings = self.warnings;
        for run in span::digit_runs(self.input) {
            let covered = self
                .words
                .iter()
                .filter_map(|w| w.span)
                .any(|s| s.start < run.end && run.start < s.end);
            if !covered {
                warnings.push(LangWarning {
                    code: LangWarningCode::NumberReading,
                    message: format!(
                        "「{}」の数字を読みに変換しています。意図した読みか確かめてください（かな書きにすると確実です）。",
                        slice_of(self.input, run)
                    ),
                    span: Some(run),
                });
            }
        }
        warnings.sort_by_key(|w| w.span.map_or(u32::MAX, |s| s.start));
        LyricLine {
            language: Language::Ja,
            text: text.to_string(),
            words: self.words,
            units: self.units,
            accent_phrases: self.accent_phrases,
            warnings,
        }
    }
}

fn slice_of(input: &[char], span: CharSpan) -> String {
    input
        .get(span.start as usize..span.end as usize)
        .map(|chars| chars.iter().collect())
        .unwrap_or_default()
}

fn to_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyzer() -> JapaneseAnalyzer {
        JapaneseAnalyzer::new().expect("辞書を読み込めること")
    }

    fn analyze(text: &str) -> LyricLine {
        analyzer().analyze(text).expect("解析できること")
    }

    fn kind_code(kind: UnitKind) -> char {
        match kind {
            UnitKind::Normal => 'N',
            UnitKind::Youon => 'Y',
            UnitKind::SmallVowel => 'S',
            UnitKind::Sokuon => 'Q',
            UnitKind::Hatsuon => 'H',
            UnitKind::Choon => 'C',
        }
    }

    #[test]
    fn moras_kinds_and_warnings() {
        use LangWarningCode::*;
        // (文, モーラ列, 種別列（kind_code の 1 文字ずつ）, 警告コード)
        let cases: &[(&str, &[&str], &str, &[LangWarningCode])] = &[
            // 拗音
            ("今日", &["キョ", "ー"], "YC", &[]),
            // 促音
            (
                "学校へ行った",
                &["ガ", "ッ", "コ", "ー", "エ", "イ", "ッ", "タ"],
                "NQNCNNQN",
                &[],
            ),
            // 撥音
            ("天気", &["テ", "ン", "キ"], "NHN", &[]),
            // 長音
            ("ありがとう", &["ア", "リ", "ガ", "ト", "ー"], "NNNNC", &[]),
            ("東京", &["ト", "ー", "キョ", "ー"], "NCYC", &[]),
            ("コーヒー", &["コ", "ー", "ヒ", "ー"], "NCNC", &[]),
            // 外来語の小書き母音
            (
                "ファンタジー",
                &["ファ", "ン", "タ", "ジ", "ー"],
                "SHNNC",
                &[],
            ),
            (
                "ティーカップ",
                &["ティ", "ー", "カ", "ッ", "プ"],
                "SCNQN",
                &[],
            ),
            // 助詞の発音（は→ワ、へ→エ）
            (
                "私は学校へ行く",
                &[
                    "ワ", "タ", "シ", "ワ", "ガ", "ッ", "コ", "ー", "エ", "イ", "ク",
                ],
                "NNNNNQNCNNN",
                &[],
            ),
            // 漢字かな交じり
            (
                "漢字かな交じり",
                &["カ", "ン", "ジ", "カ", "ナ", "マ", "ジ", "リ"],
                "NHNNNNNN",
                &[],
            ),
            // 数字は読みに変換される
            ("3時", &["サ", "ン", "ジ"], "NHN", &[NumberReading]),
            // 英字は片仮名読みされる
            (
                "ABC",
                &["エ", "イ", "ビ", "ー", "シ", "ー"],
                "NNNCNC",
                &[LatinReadAsKana],
            ),
            // 辞書にない漢字はモーラ数を数えられない
            ("𠮷", &[], "", &[UnknownWord]),
            // 辞書にないかな列の誤分割（らっち + ょ）を直す
            (
                "ほげらっちょ",
                &["ホ", "ゲ", "ラ", "ッ", "チョ"],
                "NNNQY",
                &[],
            ),
            // 句読点と空白は警告しない
            (
                "今日、いい 天気！",
                &["キョ", "ー", "イ", "イ", "テ", "ン", "キ"],
                "YCNNNHN",
                &[],
            ),
        ];

        let analyzer = analyzer();
        for &(text, moras, kinds, warnings) in cases {
            let line = analyzer.analyze(text).expect("解析できること");
            let got_moras: Vec<&str> = line.units.iter().map(|u| u.text.as_str()).collect();
            let got_kinds: String = line.units.iter().map(|u| kind_code(u.kind)).collect();
            let got_warnings: Vec<LangWarningCode> = line.warnings.iter().map(|w| w.code).collect();
            assert_eq!(got_moras, moras, "{text} のモーラ");
            assert_eq!(got_kinds, kinds, "{text} の種別");
            assert_eq!(got_warnings, warnings, "{text} の警告");
        }
    }

    #[test]
    fn dictionary_is_compatible_with_jpreprocess() {
        // 辞書と jpreprocess の版が食い違うと、読みやアクセントが壊れる。既知の文で検出する
        let line = analyze("橋を渡る");
        let moras: Vec<&str> = line.units.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(moras, ["ハ", "シ", "ヲ", "ワ", "タ", "ル"]);
        let phrases: Vec<(u32, u32, u8)> = line
            .accent_phrases
            .iter()
            .map(|p| (p.words.start, p.words.end, p.accent))
            .collect();
        assert_eq!(phrases, [(0, 2, 2), (2, 3, 0)]);
    }

    #[test]
    fn words_carry_class_reading_and_unit_ranges() {
        let line = analyze("橋を渡る");
        let words: Vec<(&str, &str, WordClass, (u32, u32))> = line
            .words
            .iter()
            .map(|w| {
                (
                    w.surface.as_str(),
                    w.reading.as_str(),
                    w.class,
                    (w.units.start, w.units.end),
                )
            })
            .collect();
        assert_eq!(
            words,
            [
                ("橋", "ハシ", WordClass::Content, (0, 2)),
                ("を", "ヲ", WordClass::Particle, (2, 3)),
                ("渡る", "ワタル", WordClass::Content, (3, 6)),
            ]
        );
        assert!(line.units.iter().all(|u| u.voiced));
        assert_eq!(line.units[3].word, 2);
    }

    #[test]
    fn particle_reading_differs_from_pronunciation() {
        let line = analyze("私は");
        let particle = &line.words[1];
        assert_eq!(particle.reading, "ハ");
        assert_eq!(line.units[particle.units.start as usize].text, "ワ");
    }

    #[test]
    fn auxiliary_verb_is_classified() {
        let line = analyze("行った");
        assert_eq!(line.words[1].class, WordClass::AuxVerb);
    }

    #[test]
    fn symbols_have_no_units_and_belong_to_no_accent_phrase() {
        let line = analyze("今日、天気");
        let comma = &line.words[1];
        assert_eq!(comma.class, WordClass::Symbol);
        assert_eq!(comma.units.start, comma.units.end);
        assert!(
            line.accent_phrases
                .iter()
                .all(|p| p.words.start > 1 || p.words.end <= 1)
        );
    }

    #[test]
    fn spans_follow_the_original_input() {
        let line = analyze("3時にABCで");
        let spans: Vec<(&str, Option<(u32, u32)>)> = line
            .words
            .iter()
            .map(|w| (w.surface.as_str(), w.span.map(|s| (s.start, s.end))))
            .collect();
        assert_eq!(
            spans,
            [
                ("三", None),
                ("時", Some((1, 2))),
                ("に", Some((2, 3))),
                ("ABC", Some((3, 6))),
                ("で", Some((6, 7))),
            ]
        );
        let warning_spans: Vec<(LangWarningCode, Option<(u32, u32)>)> = line
            .warnings
            .iter()
            .map(|w| (w.code, w.span.map(|s| (s.start, s.end))))
            .collect();
        assert_eq!(
            warning_spans,
            [
                (LangWarningCode::NumberReading, Some((0, 1))),
                (LangWarningCode::LatinReadAsKana, Some((3, 6))),
            ]
        );
    }

    #[test]
    fn halfwidth_katakana_span_covers_the_voiced_mark() {
        let line = analyze("ｶﾞｷﾞ");
        assert_eq!(line.words[0].surface, "ｶﾞ");
        assert_eq!(line.words[0].span, Some(CharSpan { start: 0, end: 2 }));
    }

    #[test]
    fn misplaced_small_kana_is_absorbed_into_the_previous_word() {
        let line = analyze("ほげらっちょ");
        assert_eq!(line.words.len(), 3);
        let last = &line.words[2];
        assert_eq!(last.surface, "らっちょ");
        assert_eq!(last.span, Some(CharSpan { start: 2, end: 6 }));
        assert_eq!(last.units, IndexRange { start: 2, end: 5 });
        assert!(line.units.iter().all(|u| u.word < 3));
        let last_unit = &line.units[4];
        assert_eq!(last_unit.text, "チョ");
        assert_eq!(last_unit.kind, UnitKind::Youon);
    }

    #[test]
    fn leading_small_kana_without_a_previous_word_is_left_alone() {
        let line = analyze("ょ");
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.units.len(), 1);
        assert_eq!(line.units[0].kind, UnitKind::Normal);
    }

    #[test]
    fn thousands_separator_is_one_number_warning() {
        let line = analyze("1,000円");
        let numbers: Vec<&LangWarning> = line
            .warnings
            .iter()
            .filter(|w| w.code == LangWarningCode::NumberReading)
            .collect();
        assert_eq!(numbers.len(), 1);
        assert_eq!(numbers[0].span, Some(CharSpan { start: 0, end: 5 }));
        assert_eq!(line.words[1].span, Some(CharSpan { start: 5, end: 6 }));
    }

    #[test]
    fn language_is_japanese() {
        assert_eq!(analyzer().language(), Language::Ja);
    }
}
