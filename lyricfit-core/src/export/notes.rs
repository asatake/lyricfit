//! 書き出し形式が共有する、音符の検証・吸着・歌詞の役割の決定。

use crate::align::SegmentKind;
use crate::lang::Language;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::kana::{RomajiState, to_hiragana, to_romaji};
use super::quantize;
use super::{AlignedScore, ExportError, Syllabic};

/// 日本語の読みの書き方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JapaneseScript {
    /// ひらがな（既定）
    #[default]
    Hiragana,
    /// カタカナ
    Katakana,
    /// ローマ字（小文字、ヘボン式寄り）
    Romaji,
}

/// 歌詞を載せない音符（歌詞の行で使わなかった音符）の扱い。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnsungNotes {
    /// 休符にする（既定）。歌詞の無い音符を「la」などで歌うソフトがあるため
    #[default]
    Rest,
    /// 音高を残し、歌詞を付けない
    Note,
}

pub(crate) fn unsupported<T>(msg: impl Into<String>) -> Result<T, ExportError> {
    Err(ExportError::Unsupported(msg.into()))
}

/// `snap_quarters` が 0 以上の有限な数であることを確かめる。
pub(crate) fn check_snap_quarters(snap_quarters: f64) -> Result<(), ExportError> {
    if !snap_quarters.is_finite() || snap_quarters < 0.0 {
        return Err(ExportError::InvalidOptions(
            "snap_quarters は 0 以上の有限な数で指定してください".to_string(),
        ));
    }
    Ok(())
}

/// 音符の境界を格子に吸着させた写しを返す。元の `score` は変えない。
/// 吸着後の入力も `validate` を通すので、不正な結果は出力になる前にエラーになる。
pub(crate) fn snap_score(score: &AlignedScore, snap_quarters: f64) -> AlignedScore {
    let tol = quantize::quarters_to_ticks(snap_quarters, score.ppq);
    let spans: Vec<(u64, u64)> = score.notes.iter().map(|n| (n.tick, n.dur)).collect();
    let snapped = quantize::snap_notes(&spans, score.ppq, tol);
    let mut out = score.clone();
    for (n, (tick, dur)) in out.notes.iter_mut().zip(snapped) {
        n.tick = tick;
        n.dur = dur;
    }
    out
}

/// 壊れた入力を弾き、最後の音符の終わりの tick を返す。
pub(crate) fn validate(score: &AlignedScore) -> Result<u64, ExportError> {
    if score.ppq == 0 {
        return unsupported("ppq が 0 のため、tick を拍に直せません");
    }
    if score.notes.is_empty() {
        return unsupported("音符が 1 つも無いため、書き出す内容がありません");
    }
    let mut cursor = 0u64;
    for (i, n) in score.notes.iter().enumerate() {
        if n.dur == 0 {
            return unsupported(format!("{} 番目の音符の長さが 0 です", i + 1));
        }
        if n.pitch > 127 {
            return unsupported(format!(
                "{} 番目の音符の音高 {} が MIDI の範囲外です",
                i + 1,
                n.pitch
            ));
        }
        if n.tick < cursor {
            return unsupported(format!(
                "{} 番目の音符が前の音符と重なっているか、順序が逆です",
                i + 1
            ));
        }
        let Some(next) = n.tick.checked_add(n.dur) else {
            return unsupported(format!("{} 番目の音符の終わりが大きすぎます", i + 1));
        };
        cursor = next;
    }
    if score
        .tempo
        .iter()
        .any(|t| !t.bpm.is_finite() || t.bpm <= 0.0)
    {
        return unsupported("テンポが正の有限な値ではありません");
    }
    Ok(cursor)
}

/// 変換済みの歌詞 1 音節。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextSpec {
    pub(crate) text: String,
    pub(crate) lang: Language,
    pub(crate) syllabic: Option<Syllabic>,
}

#[derive(Debug)]
pub(crate) enum Role {
    Silent,
    Text(TextSpec),
    /// 伸ばす。値は、伸ばす元の語の言語
    Hold(Language),
}

pub(crate) struct ResolvedRoles {
    pub(crate) roles: Vec<Role>,
    /// 休符として書く音符か（`unsung_rest` のとき、歌詞の行で使わなかった音符）
    pub(crate) rest_flags: Vec<bool>,
    /// 綴りが空で、hold と同じ扱いにした音節の語（重複なし、出現順）
    pub(crate) words: Vec<String>,
    pub(crate) fragments: usize,
}

pub(crate) fn resolve_roles(
    score: &AlignedScore,
    japanese: JapaneseScript,
    unsung_rest: bool,
) -> ResolvedRoles {
    let mut roles: Vec<Role> = Vec::with_capacity(score.notes.len());
    let mut rest_flags: Vec<bool> = Vec::with_capacity(score.notes.len());
    let mut words: Vec<String> = Vec::new();
    let mut fragments = 0usize;
    let mut last_surface = "";
    let mut romaji = RomajiState::default();
    let mut prev_phrase = None;
    // 伸ばしの `lang` は行の言語なので、日英混在の行では伸ばす元の語の言語と食い違う
    let mut sung_lang: Option<Language> = None;

    for n in &score.notes {
        if prev_phrase != Some(n.phrase) {
            romaji = RomajiState::default();
            prev_phrase = Some(n.phrase);
            sung_lang = None;
        }
        let Some(l) = &n.lyric else {
            roles.push(Role::Silent);
            rest_flags.push(false);
            continue;
        };
        if !l.surface.is_empty() {
            last_surface = &l.surface;
        }
        let (role, rest) = match l.kind {
            SegmentKind::Rest => (Role::Silent, unsung_rest),
            SegmentKind::Hold => (Role::Hold(sung_lang.unwrap_or(l.lang)), false),
            SegmentKind::Normal | SegmentKind::SplitContinuation if l.reading.is_empty() => {
                fragments += 1;
                if !last_surface.is_empty() && !words.iter().any(|w| w == last_surface) {
                    words.push(last_surface.to_string());
                }
                // 語が閉じないと、前の音節が次の語につながってしまう
                if matches!(l.syllabic, Some(Syllabic::End)) {
                    close_open_word(&mut roles);
                }
                (Role::Hold(l.lang), false)
            }
            SegmentKind::Normal | SegmentKind::SplitContinuation => {
                sung_lang = Some(l.lang);
                let text = match (l.lang, japanese) {
                    (Language::Ja, JapaneseScript::Hiragana) => to_hiragana(&l.reading),
                    (Language::Ja, JapaneseScript::Romaji) => to_romaji(&l.reading, &mut romaji),
                    _ => l.reading.clone(),
                };
                (
                    Role::Text(TextSpec {
                        text,
                        lang: l.lang,
                        syllabic: l.syllabic,
                    }),
                    false,
                )
            }
        };
        roles.push(role);
        rest_flags.push(rest);
    }
    ResolvedRoles {
        roles,
        rest_flags,
        words,
        fragments,
    }
}

/// 直前の語の最後の音節が hold になったとき、その手前の音節を語の末尾にする。
fn close_open_word(roles: &mut [Role]) {
    for role in roles.iter_mut().rev() {
        match role {
            Role::Silent => return,
            Role::Hold(_) => {}
            Role::Text(t) => {
                t.syllabic = match t.syllabic {
                    Some(Syllabic::Begin) => Some(Syllabic::Single),
                    Some(Syllabic::Middle) => Some(Syllabic::End),
                    other => other,
                };
                return;
            }
        }
    }
}

/// 形式が省く情報のうち、全形式に共通する「表記」と「フレーズ番号」。入力にあるものだけを挙げる。
pub(crate) fn omitted_surface_and_phrase(score: &AlignedScore) -> Vec<String> {
    let mut out = Vec::new();
    if score
        .notes
        .iter()
        .any(|n| n.lyric.as_ref().is_some_and(|l| !l.surface.is_empty()))
    {
        out.push("表記".to_string());
    }
    if !score.notes.is_empty() {
        out.push("フレーズ番号".to_string());
    }
    out
}

/// 綴りが空の音節を hold として書いたことを知らせる項目。
pub(crate) fn omitted_empty_fragments(words: &[String], fragments: usize) -> Option<String> {
    if fragments == 0 {
        None
    } else if words.is_empty() {
        Some("綴りが空の音節".to_string())
    } else {
        Some(format!("綴りが空の音節（{}）", words.join("、")))
    }
}
