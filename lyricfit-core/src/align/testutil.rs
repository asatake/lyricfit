//! 単体テスト用に `Phrase` と `LyricLine` を手で組み立てる補助。

use crate::lang::{
    AccentPhrase, IndexRange, Language, LyricLine, Stress, SungUnit, UnitKind, Word, WordClass,
};
use crate::melody::{BeatStrength, Capacity, Note, Phrase};

/// 480 tick の 4 分音符。強さと音高を指定する。メリスマ候補・長音符・2 モーラ可ではない。
pub(crate) fn note(idx: u32, beat: BeatStrength, pitch: u8) -> Note {
    Note {
        idx,
        tick: u64::from(idx) * 480,
        dur: 480,
        pitch,
        bar: 1,
        beat,
        syncopated: false,
        long: false,
        high: false,
        melisma_candidate: false,
        two_mora: false,
    }
}

pub(crate) fn phrase_of(notes: Vec<Note>) -> Phrase {
    let end = notes.last().map_or(0, |n| n.tick + n.dur);
    let n = u32::try_from(notes.len()).unwrap_or(0);
    Phrase {
        id: 0,
        bar: 1,
        start_tick: 0,
        end_tick: end,
        notes,
        groups: vec![n],
        capacity: Capacity {
            min: n,
            typical: n,
            max: n,
        },
    }
}

/// 表層・分類・歌う単位（発音と種別）。
pub(crate) type WordSpec<'a> = (&'a str, WordClass, &'a [(&'a str, UnitKind)]);

/// 語ごとに表層・分類・歌う単位を渡して `LyricLine` を作る。
/// アクセント句は `(開始語, 終了語, 型)` で指定する。
pub(crate) fn line_of(words: &[WordSpec], accents: &[(u32, u32, u8)]) -> LyricLine {
    let mut out_words = Vec::new();
    let mut units = Vec::new();
    for (wi, (surface, class, us)) in words.iter().enumerate() {
        let start = units.len() as u32;
        for (text, kind) in us.iter() {
            units.push(SungUnit {
                text: (*text).to_string(),
                kind: *kind,
                word: wi as u32,
                voiced: true,
                stress: None,
                phonemes: Vec::new(),
            });
        }
        out_words.push(Word {
            surface: (*surface).to_string(),
            span: None,
            reading: us.iter().map(|(t, _)| *t).collect(),
            class: *class,
            pos: String::new(),
            units: IndexRange {
                start,
                end: units.len() as u32,
            },
            lang: Language::Ja,
            alt_unit_counts: Vec::new(),
        });
    }
    LyricLine {
        language: Language::Ja,
        text: words.iter().map(|(s, _, _)| *s).collect(),
        words: out_words,
        units,
        accent_phrases: accents
            .iter()
            .map(|&(s, e, a)| AccentPhrase {
                words: IndexRange { start: s, end: e },
                accent: a,
            })
            .collect(),
        warnings: Vec::new(),
    }
}

/// 全部を通常のモーラ 1 語として並べた行。アクセント句はなし。
pub(crate) fn plain_line(texts: &[&str]) -> LyricLine {
    let us: Vec<(&str, UnitKind)> = texts.iter().map(|t| (*t, UnitKind::Normal)).collect();
    line_of(&[("語", WordClass::Content, &us[..])], &[])
}

/// 英語の語の指定。表層、音節ごとの断片と強勢、別の発音の音節数。
pub(crate) type EnglishWordSpec<'a> = (&'a str, &'a [(&'a str, Stress)], &'a [u32]);

/// 英語の語から `LyricLine` を作る。
pub(crate) fn english_line(words: &[EnglishWordSpec]) -> LyricLine {
    let mut out_words = Vec::new();
    let mut units = Vec::new();
    for (wi, (surface, syllables, alts)) in words.iter().enumerate() {
        let start = units.len() as u32;
        for (text, stress) in syllables.iter() {
            units.push(SungUnit {
                text: (*text).to_string(),
                kind: UnitKind::Syllable,
                word: wi as u32,
                voiced: true,
                stress: Some(*stress),
                phonemes: Vec::new(),
            });
        }
        out_words.push(Word {
            surface: (*surface).to_string(),
            span: None,
            reading: syllables
                .iter()
                .map(|(t, _)| *t)
                .collect::<Vec<_>>()
                .join("-"),
            class: WordClass::Content,
            pos: String::new(),
            units: IndexRange {
                start,
                end: units.len() as u32,
            },
            lang: Language::En,
            alt_unit_counts: alts.to_vec(),
        });
    }
    LyricLine {
        language: Language::En,
        text: words
            .iter()
            .map(|(s, _, _)| *s)
            .collect::<Vec<_>>()
            .join(" "),
        words: out_words,
        units,
        accent_phrases: Vec::new(),
        warnings: Vec::new(),
    }
}
