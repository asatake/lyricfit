//! 読み（発音のカタカナ）のひらがな・ローマ字への変換。形式に依存しない。

/// カタカナをひらがなにする。カタカナ以外（`ー` を含む）はそのまま通す。
pub(crate) fn to_hiragana(reading: &str) -> String {
    reading
        .chars()
        .map(|c| match c {
            // ァ〜ヶ、ヽ、ヾ
            '\u{30A1}'..='\u{30F6}' | '\u{30FD}' | '\u{30FE}' => {
                char::from_u32(u32::from(c) - 0x60).unwrap_or(c)
            }
            _ => c,
        })
        .collect()
}

/// ローマ字変換の持ち越し状態。`ー` が直前の母音を繰り返すため、音符をまたいで持ち回る。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RomajiState {
    vowel: Option<char>,
}

/// 2 文字でひとまとまりになる綴り。単独の変換より先に引く。
const COMBOS: &[(&str, &str)] = &[
    ("キャ", "kya"),
    ("キュ", "kyu"),
    ("キョ", "kyo"),
    ("ギャ", "gya"),
    ("ギュ", "gyu"),
    ("ギョ", "gyo"),
    ("シャ", "sha"),
    ("シュ", "shu"),
    ("ショ", "sho"),
    ("シェ", "she"),
    ("ジャ", "ja"),
    ("ジュ", "ju"),
    ("ジョ", "jo"),
    ("ジェ", "je"),
    ("ヂャ", "ja"),
    ("ヂュ", "ju"),
    ("ヂョ", "jo"),
    ("チャ", "cha"),
    ("チュ", "chu"),
    ("チョ", "cho"),
    ("チェ", "che"),
    ("ニャ", "nya"),
    ("ニュ", "nyu"),
    ("ニョ", "nyo"),
    ("ヒャ", "hya"),
    ("ヒュ", "hyu"),
    ("ヒョ", "hyo"),
    ("ビャ", "bya"),
    ("ビュ", "byu"),
    ("ビョ", "byo"),
    ("ピャ", "pya"),
    ("ピュ", "pyu"),
    ("ピョ", "pyo"),
    ("ミャ", "mya"),
    ("ミュ", "myu"),
    ("ミョ", "myo"),
    ("リャ", "rya"),
    ("リュ", "ryu"),
    ("リョ", "ryo"),
    ("ファ", "fa"),
    ("フィ", "fi"),
    ("フェ", "fe"),
    ("フォ", "fo"),
    ("フュ", "fyu"),
    ("ティ", "ti"),
    ("ディ", "di"),
    ("トゥ", "tu"),
    ("ドゥ", "du"),
    ("テュ", "tyu"),
    ("デュ", "dyu"),
    ("ウィ", "wi"),
    ("ウェ", "we"),
    ("ウォ", "wo"),
    ("ツァ", "tsa"),
    ("ツィ", "tsi"),
    ("ツェ", "tse"),
    ("ツォ", "tso"),
    ("イェ", "ye"),
    ("ヴァ", "va"),
    ("ヴィ", "vi"),
    ("ヴェ", "ve"),
    ("ヴォ", "vo"),
    ("ヴュ", "vyu"),
    ("クァ", "kwa"),
    ("クィ", "kwi"),
    ("クェ", "kwe"),
    ("クォ", "kwo"),
    ("グァ", "gwa"),
];

const SINGLES: &[(char, &str)] = &[
    ('ア', "a"),
    ('イ', "i"),
    ('ウ', "u"),
    ('エ', "e"),
    ('オ', "o"),
    ('ァ', "a"),
    ('ィ', "i"),
    ('ゥ', "u"),
    ('ェ', "e"),
    ('ォ', "o"),
    ('カ', "ka"),
    ('キ', "ki"),
    ('ク', "ku"),
    ('ケ', "ke"),
    ('コ', "ko"),
    ('ガ', "ga"),
    ('ギ', "gi"),
    ('グ', "gu"),
    ('ゲ', "ge"),
    ('ゴ', "go"),
    ('サ', "sa"),
    ('シ', "shi"),
    ('ス', "su"),
    ('セ', "se"),
    ('ソ', "so"),
    ('ザ', "za"),
    ('ジ', "ji"),
    ('ズ', "zu"),
    ('ゼ', "ze"),
    ('ゾ', "zo"),
    ('タ', "ta"),
    ('チ', "chi"),
    ('ツ', "tsu"),
    ('テ', "te"),
    ('ト', "to"),
    ('ダ', "da"),
    ('ヂ', "ji"),
    ('ヅ', "zu"),
    ('デ', "de"),
    ('ド', "do"),
    ('ナ', "na"),
    ('ニ', "ni"),
    ('ヌ', "nu"),
    ('ネ', "ne"),
    ('ノ', "no"),
    ('ハ', "ha"),
    ('ヒ', "hi"),
    ('フ', "fu"),
    ('ヘ', "he"),
    ('ホ', "ho"),
    ('バ', "ba"),
    ('ビ', "bi"),
    ('ブ', "bu"),
    ('ベ', "be"),
    ('ボ', "bo"),
    ('パ', "pa"),
    ('ピ', "pi"),
    ('プ', "pu"),
    ('ペ', "pe"),
    ('ポ', "po"),
    ('マ', "ma"),
    ('ミ', "mi"),
    ('ム', "mu"),
    ('メ', "me"),
    ('モ', "mo"),
    ('ヤ', "ya"),
    ('ユ', "yu"),
    ('ヨ', "yo"),
    ('ャ', "ya"),
    ('ュ', "yu"),
    ('ョ', "yo"),
    ('ラ', "ra"),
    ('リ', "ri"),
    ('ル', "ru"),
    ('レ', "re"),
    ('ロ', "ro"),
    ('ワ', "wa"),
    ('ヮ', "wa"),
    ('ヰ', "i"),
    ('ヱ', "e"),
    ('ヲ', "o"),
    ('ン', "n"),
    ('ヴ', "vu"),
];

const SOKUON: char = 'ッ';
const LONG_VOWEL: char = 'ー';

/// `chars[at..]` の先頭にある綴りと、その文字数。
fn lookup(chars: &[char], at: usize) -> Option<(&'static str, usize)> {
    let first = *chars.get(at)?;
    if let Some(&second) = chars.get(at + 1)
        && let Some(&(_, r)) = COMBOS.iter().find(|(k, _)| {
            let mut it = k.chars();
            it.next() == Some(first) && it.next() == Some(second)
        })
    {
        return Some((r, 2));
    }
    SINGLES
        .iter()
        .find(|(k, _)| *k == first)
        .map(|&(_, r)| (r, 1))
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'i' | 'u' | 'e' | 'o')
}

/// カタカナの読みをローマ字（小文字、ヘボン式寄り）にする。
///
/// - `ッ` は、同じ読みの中で次に子音があればその子音を重ね（`チ` の前は `t`）、なければ `cl`
/// - `ー` は `state` の直前の母音。母音が無ければそのまま通す
/// - 変換表に無い文字はそのまま通す
pub(crate) fn to_romaji(reading: &str, state: &mut RomajiState) -> String {
    let chars: Vec<char> = reading.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c == SOKUON {
            match lookup(&chars, i + 1) {
                Some((r, _)) if r != "n" && !r.starts_with(is_vowel) => {
                    out.push_str(if r.starts_with("ch") {
                        "t"
                    } else {
                        r.get(..1).unwrap_or_default()
                    });
                }
                _ => {
                    out.push_str("cl");
                    state.vowel = None;
                }
            }
            i += 1;
        } else if c == LONG_VOWEL {
            out.push(state.vowel.unwrap_or(LONG_VOWEL));
            i += 1;
        } else if let Some((r, len)) = lookup(&chars, i) {
            out.push_str(r);
            state.vowel = r.chars().last().filter(|&v| is_vowel(v));
            i += len;
        } else {
            out.push(c);
            state.vowel = None;
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn romaji(s: &str) -> String {
        to_romaji(s, &mut RomajiState::default())
    }

    #[test]
    fn hiragana_conversion() {
        for (input, expected) in [
            ("ア", "あ"),
            ("ヲ", "を"),
            ("アメ", "あめ"),
            ("ヴ", "ゔ"),
            ("ッ", "っ"),
            ("ー", "ー"),
            ("a1、", "a1、"),
            ("あ", "あ"),
        ] {
            assert_eq!(to_hiragana(input), expected, "{input}");
        }
    }

    #[test]
    fn romaji_table() {
        for (input, expected) in [
            ("ア", "a"),
            ("ソ", "so"),
            ("シ", "shi"),
            ("チ", "chi"),
            ("ツ", "tsu"),
            ("フ", "fu"),
            ("ジ", "ji"),
            ("ヂ", "ji"),
            ("ヅ", "zu"),
            ("ヲ", "o"),
            ("ン", "n"),
            ("ヴ", "vu"),
            ("ワ", "wa"),
            ("キャ", "kya"),
            ("シュ", "shu"),
            ("ジョ", "jo"),
            ("チャ", "cha"),
            ("リョ", "ryo"),
            ("ファ", "fa"),
            ("ティ", "ti"),
            ("ディ", "di"),
            ("トゥ", "tu"),
            ("ウィ", "wi"),
            ("ウェ", "we"),
            ("ウォ", "wo"),
            ("シェ", "she"),
            ("ジェ", "je"),
            ("チェ", "che"),
            ("ツァ", "tsa"),
            ("イェ", "ye"),
            ("ヴァ", "va"),
            ("アメ", "ame"),
            ("ニホン", "nihon"),
        ] {
            assert_eq!(romaji(input), expected, "{input}");
        }
    }

    #[test]
    fn sokuon_doubles_next_consonant_or_becomes_cl() {
        for (input, expected) in [
            ("キッテ", "kitte"),
            ("マッチ", "matchi"),
            ("ニッシ", "nisshi"),
            ("ザッ", "zacl"),
            ("ッ", "cl"),
            ("アッア", "acla"),
            ("アッン", "acln"),
        ] {
            assert_eq!(romaji(input), expected, "{input}");
        }
    }

    #[test]
    fn long_vowel_repeats_previous_vowel_across_notes() {
        let mut state = RomajiState::default();
        assert_eq!(to_romaji("コ", &mut state), "ko");
        assert_eq!(to_romaji("ー", &mut state), "o");
        assert_eq!(to_romaji("ー", &mut state), "o");
        assert_eq!(to_romaji("キ", &mut state), "ki");
        assert_eq!(to_romaji("ー", &mut state), "i");
        assert_eq!(romaji("オー"), "oo");
    }

    #[test]
    fn long_vowel_without_a_vowel_passes_through() {
        assert_eq!(romaji("ー"), "ー");
        assert_eq!(romaji("ンー"), "nー");
        let mut state = RomajiState::default();
        assert_eq!(to_romaji("ッ", &mut state), "cl");
        assert_eq!(to_romaji("ー", &mut state), "ー");
    }

    #[test]
    fn unknown_characters_pass_through_and_reset_the_vowel() {
        assert_eq!(romaji("A1、"), "A1、");
        assert_eq!(romaji("ア、ー"), "a、ー");
        assert_eq!(romaji(""), "");
    }
}
