//! 単体テスト用に `Phrase` と `LyricLine` を手で組み立てる補助。

use crate::lang::{
    AccentPhrase, IndexRange, Language, LyricLine, SungUnit, UnitKind, Word, WordClass,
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
