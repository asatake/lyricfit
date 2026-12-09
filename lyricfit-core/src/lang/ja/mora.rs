//! jpreprocess のモーラから、歌う単位の文字列と種別を決める。

use jpreprocess_core::pronunciation::{Mora, MoraEnum};

use crate::lang::UnitKind;

const YOUON_SECOND: &[char] = &['ャ', 'ュ', 'ョ', 'ヮ'];
const SMALL_VOWEL_SECOND: &[char] = &['ァ', 'ィ', 'ゥ', 'ェ', 'ォ'];

/// モーラが歌う単位になるか。読点とポーズ（？）は単位にしない。
pub fn is_unit(mora_enum: MoraEnum) -> bool {
    !matches!(mora_enum, MoraEnum::Touten | MoraEnum::Question)
}

/// モーラの発音（カタカナ）。無声化の印（’）は付けない。
pub fn unit_text(mora_enum: MoraEnum) -> String {
    Mora {
        mora_enum,
        is_voiced: true,
    }
    .to_string()
}

/// 単独の小書き文字（ャュョァィゥェォ）の発音か。語頭に出ると誤分割の目印になる。
pub fn is_small_kana(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(c), None) if matches!(c, 'ャ' | 'ュ' | 'ョ') || SMALL_VOWEL_SECOND.contains(&c)
    )
}

/// モーラの種別。
///
/// 拗音と小書き母音は列挙子が多いため、発音の 2 文字目で判定する。
pub fn unit_kind(mora_enum: MoraEnum) -> UnitKind {
    match mora_enum {
        MoraEnum::Xtsu => UnitKind::Sokuon,
        MoraEnum::N => UnitKind::Hatsuon,
        MoraEnum::Long => UnitKind::Choon,
        _ => kind_of_text(&unit_text(mora_enum)),
    }
}

/// 発音の文字列から、拗音・小書き母音・通常を判定する。
pub fn kind_of_text(text: &str) -> UnitKind {
    match text.chars().nth(1) {
        Some(c) if YOUON_SECOND.contains(&c) => UnitKind::Youon,
        Some(c) if SMALL_VOWEL_SECOND.contains(&c) => UnitKind::SmallVowel,
        _ => UnitKind::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_text_and_kind_for_each_category() {
        let cases = [
            (MoraEnum::Ka, "カ", UnitKind::Normal),
            (MoraEnum::Kya, "キャ", UnitKind::Youon),
            (MoraEnum::Kyu, "キュ", UnitKind::Youon),
            (MoraEnum::Kyo, "キョ", UnitKind::Youon),
            (MoraEnum::Sho, "ショ", UnitKind::Youon),
            (MoraEnum::Fa, "ファ", UnitKind::SmallVowel),
            (MoraEnum::Thi, "ティ", UnitKind::SmallVowel),
            (MoraEnum::Xtsu, "ッ", UnitKind::Sokuon),
            (MoraEnum::N, "ン", UnitKind::Hatsuon),
            (MoraEnum::Long, "ー", UnitKind::Choon),
        ];
        for (mora_enum, text, kind) in cases {
            assert_eq!(unit_text(mora_enum), text, "{mora_enum:?} の発音");
            assert_eq!(unit_kind(mora_enum), kind, "{mora_enum:?} の種別");
        }
    }

    #[test]
    fn unvoiced_mark_is_not_part_of_unit_text() {
        let mora = Mora {
            mora_enum: MoraEnum::Ki,
            is_voiced: false,
        };
        assert_eq!(mora.to_string(), "キ’");
        assert_eq!(unit_text(mora.mora_enum), "キ");
    }

    #[test]
    fn punctuation_moras_are_not_units() {
        assert!(!is_unit(MoraEnum::Touten));
        assert!(!is_unit(MoraEnum::Question));
        assert!(is_unit(MoraEnum::Ka));
        assert!(is_unit(MoraEnum::Long));
    }

    #[test]
    fn kind_of_text_looks_at_the_second_char() {
        assert_eq!(kind_of_text("チョ"), UnitKind::Youon);
        assert_eq!(kind_of_text("ウォ"), UnitKind::SmallVowel);
        assert_eq!(kind_of_text("チ"), UnitKind::Normal);
        assert_eq!(kind_of_text("ッ"), UnitKind::Normal);
    }
}
