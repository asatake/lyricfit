//! 整列の経路と言語処理の警告から、違反を組み立てる。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::lang::{LangWarningCode, LyricLine, Stress, UnitKind};
use crate::melody::Phrase;

use super::dp::{Kind, Path, Step};

/// 違反の重さ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// 直さないと歌えない
    Error,
    /// 歌えるが不自然になりやすい
    Warn,
    /// 参考情報
    Info,
}

/// 違反の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ViolationCode {
    /// 音符が足りず、モーラ（英語では音節）が乗らない
    MoraOverflow,
    /// モーラ（英語では音節）が足りず、音符が余る・無理に伸ばす
    MoraUnderflow,
    ParticleOnStrongBeat,
    SpecialMoraOnStrongBeat,
    ClosedSyllableOnLongNote,
    AccentContourMismatch,
    /// 多音節語の強勢のない音節が強拍に乗る
    EnglishStressMismatch,
    PackUsed,
    SplitUsed,
    UnknownWord,
    NumberReading,
    EstimatedSyllables,
    /// 必須フレーズが渡した行に含まれない
    MissingRequiredPhrase,
}

/// LLM が直しやすい形の違反。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Violation {
    pub code: ViolationCode,
    pub severity: Severity,
    /// `Phrase::id`。曲全体の指定に対する違反では `None`
    pub phrase: Option<u32>,
    /// `Note::idx`
    pub note_idx: Option<u32>,
    /// 行内の歌う単位の番号
    pub mora_idx: Option<u32>,
    pub message_ja: String,
}

pub(crate) fn collect(phrase: &Phrase, line: &LyricLine, path: &Path) -> Vec<Violation> {
    let b = Builder { phrase, line };
    let mut out = b.lang_warnings();
    for step in &path.steps {
        out.extend(b.step_violations(step));
    }
    out.extend(b.overflow(path));
    out.extend(b.underflow(path));
    out
}

struct Builder<'a> {
    phrase: &'a Phrase,
    line: &'a LyricLine,
}

impl Builder<'_> {
    fn violation(
        &self,
        code: ViolationCode,
        severity: Severity,
        note_idx: Option<u32>,
        mora_idx: Option<u32>,
        message: String,
    ) -> Violation {
        Violation {
            code,
            severity,
            phrase: Some(self.phrase.id),
            note_idx,
            mora_idx,
            message_ja: format!("フレーズ {}: {message}", self.phrase.id),
        }
    }

    /// メッセージで歌う単位を指す語。英語だけの行は「音節」、日英混在は「モーラ（音節）」。
    fn unit_noun(&self) -> &'static str {
        let syllables = self
            .line
            .units
            .iter()
            .filter(|u| u.kind == UnitKind::Syllable)
            .count();
        if syllables == 0 {
            "モーラ"
        } else if syllables == self.line.units.len() {
            "音節"
        } else {
            "モーラ（音節）"
        }
    }

    /// 辞書に別の発音があり、音節数が `pick` を満たす語の案内。語順、音節数の昇順に並べる。
    fn variant_hints(&self, pick: impl Fn(u32, u32) -> bool) -> String {
        let mut out = String::new();
        for word in &self.line.words {
            let own = word.units.end.saturating_sub(word.units.start);
            for &count in word.alt_unit_counts.iter().filter(|&&c| pick(c, own)) {
                out.push_str(&format!(
                    "「{}」は {count} 音節でも歌えます。",
                    word.surface
                ));
            }
        }
        out
    }

    fn unit_text(&self, j: usize) -> &str {
        self.line.units.get(j).map_or("", |u| u.text.as_str())
    }

    fn word_surface(&self, j: usize) -> &str {
        self.line
            .units
            .get(j)
            .and_then(|u| self.line.words.get(u.word as usize))
            .map_or("", |w| w.surface.as_str())
    }

    fn note_idx(&self, i: usize) -> Option<u32> {
        self.phrase.notes.get(i).map(|n| n.idx)
    }

    fn lang_warnings(&self) -> Vec<Violation> {
        self.line
            .warnings
            .iter()
            .map(|w| {
                let (code, severity) = match w.code {
                    LangWarningCode::UnknownWord => (ViolationCode::UnknownWord, Severity::Warn),
                    LangWarningCode::NumberReading => {
                        (ViolationCode::NumberReading, Severity::Info)
                    }
                    LangWarningCode::EstimatedSyllables => {
                        (ViolationCode::EstimatedSyllables, Severity::Warn)
                    }
                };
                self.violation(code, severity, None, None, w.message.clone())
            })
            .collect()
    }

    fn step_violations(&self, step: &Step) -> Vec<Violation> {
        let mut out = Vec::new();
        if !matches!(
            step.kind,
            Kind::Sing | Kind::PackSpecial | Kind::Pack | Kind::Split
        ) {
            return out;
        }
        let (i, j) = (step.note, step.unit);
        let note_idx = self.note_idx(i);
        let n = note_idx.unwrap_or_default();
        let mora = Some(j as u32);
        let text = self.unit_text(j);
        let surface = self.word_surface(j);
        let ev = &step.events;

        if ev.particle_on_strong {
            out.push(self.violation(
                ViolationCode::ParticleOnStrongBeat,
                Severity::Warn,
                note_idx,
                mora,
                format!(
                    "助詞「{surface}」が強拍（音符 {n}）に乗っています。語順を入れ替えるか、助詞を弱拍に回してください。"
                ),
            ));
        }
        if ev.unstressed_on_strong {
            let primary = self
                .line
                .units
                .iter()
                .filter(|u| {
                    self.line.units.get(j).is_some_and(|cur| cur.word == u.word)
                        && u.stress == Some(Stress::Primary)
                })
                .map(|u| u.text.as_str())
                .next();
            let advice = match primary {
                Some(p) => format!("強勢のある音節（{p}）を強拍に置くか、語を入れ替えてください。"),
                None => "語を入れ替えてください。".to_string(),
            };
            out.push(self.violation(
                ViolationCode::EnglishStressMismatch,
                Severity::Warn,
                note_idx,
                mora,
                format!(
                    "「{surface}」の強勢のない音節「{text}」が強拍（音符 {n}）に乗っています。{advice}"
                ),
            ));
        }
        if ev.special_on_strong {
            out.push(self.violation(
                ViolationCode::SpecialMoraOnStrongBeat,
                Severity::Warn,
                note_idx,
                mora,
                format!(
                    "特殊拍「{text}」（語「{surface}」）が強拍（音符 {n}）に乗っています。直前のモーラと同じ音符にまとめるか、通常のモーラで始まる語に替えてください。"
                ),
            ));
        }
        if ev.closed_on_long {
            let last = if step.kind == Kind::Sing { j } else { j + 1 };
            out.push(self.violation(
                ViolationCode::ClosedSyllableOnLongNote,
                Severity::Warn,
                note_idx,
                Some(last as u32),
                format!(
                    "長い音符（音符 {n}）の最後に「{}」（語「{}」）が乗っています。詰まる音は伸ばせないため、母音で終わる語に替えるか、短い音符に回してください。",
                    self.unit_text(last),
                    self.word_surface(last),
                ),
            ));
        }
        if ev.accent_mismatch {
            let prev_n = i
                .checked_sub(1)
                .and_then(|p| self.note_idx(p))
                .unwrap_or_default();
            let rising = self
                .phrase
                .notes
                .get(i)
                .zip(i.checked_sub(1).and_then(|p| self.phrase.notes.get(p)))
                .is_some_and(|(cur, prev)| cur.pitch > prev.pitch);
            let (accent, melody) = if rising {
                ("下がる", "上がっています")
            } else {
                ("上がる", "下がっています")
            };
            out.push(self.violation(
                ViolationCode::AccentContourMismatch,
                Severity::Info,
                note_idx,
                mora,
                format!(
                    "語「{surface}」のアクセントでは「{}」から「{text}」へ{accent}ところが、旋律（音符 {prev_n} から {n}）は{melody}。アクセントに合う語に替えるか、許容してください。",
                    j.checked_sub(1).map_or("", |p| self.unit_text(p)),
                ),
            ));
        }
        match step.kind {
            Kind::Pack => out.push(self.violation(
                ViolationCode::PackUsed,
                Severity::Info,
                note_idx,
                mora,
                format!(
                    "音符 {n} に「{text}」「{}」の 2 {}を詰め込んでいます。リズムが細かくなります。",
                    self.unit_text(j + 1),
                    self.unit_noun()
                ),
            )),
            Kind::Split => out.push(self.violation(
                ViolationCode::SplitUsed,
                Severity::Info,
                note_idx,
                mora,
                format!(
                    "音符 {n} を半分に分けて「{text}」「{}」を置いています。リズムが変わります。",
                    self.unit_text(j + 1)
                ),
            )),
            _ => {}
        }
        out
    }

    fn overflow(&self, path: &Path) -> Option<Violation> {
        let dropped: Vec<usize> = path
            .steps
            .iter()
            .filter(|s| s.kind == Kind::Drop)
            .map(|s| s.unit)
            .collect();
        let first = *dropped.first()?;
        let texts: Vec<&str> = dropped.iter().map(|&j| self.unit_text(j)).collect();
        let count = dropped.len();
        let noun = self.unit_noun();
        Some(self.violation(
            ViolationCode::MoraOverflow,
            Severity::Error,
            None,
            Some(first as u32),
            format!(
                "音符が足りず、{noun}が {count} 個乗りません（乗らない{noun}: {}）。歌詞を {count} {noun}削るか、allow_pack や allow_split を有効にしてください。{}",
                texts.join("・"),
                self.variant_hints(|alt, own| alt < own),
            ),
        ))
    }

    fn underflow(&self, path: &Path) -> Option<Violation> {
        let mut rests = Vec::new();
        let mut forced = Vec::new();
        for s in &path.steps {
            let Some(note) = self.phrase.notes.get(s.note) else {
                continue;
            };
            let idx = note.idx;
            match s.kind {
                Kind::Rest => rests.push((s.note, idx)),
                // 係数は経路の選び方にだけ効かせる。係数を 0 にしても違反は音符の性質で出す
                Kind::Hold if !note.melisma_candidate => forced.push((s.note, idx)),
                _ => {}
            }
        }
        let first = rests
            .iter()
            .chain(forced.iter())
            .map(|&(pos, idx)| (pos, idx))
            .min()?;
        let severity = if rests.is_empty() {
            Severity::Warn
        } else {
            Severity::Error
        };
        let list = |v: &[(usize, u32)]| {
            v.iter()
                .map(|&(_, idx)| idx.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let total = rests.len() + forced.len();
        let noun = self.unit_noun();
        let mut msg = format!(
            "{noun}が足りません。使われない音符が {} 個、無理に伸ばす音符が {} 個あります",
            rests.len(),
            forced.len()
        );
        if !rests.is_empty() {
            msg.push_str(&format!("（使われない音符: {}）", list(&rests)));
        }
        if !forced.is_empty() {
            msg.push_str(&format!("（無理に伸ばす音符: {}）", list(&forced)));
        }
        msg.push_str(&format!("。{noun}をあと {total} 個足してください。"));
        msg.push_str(&self.variant_hints(|alt, own| alt > own));
        Some(self.violation(
            ViolationCode::MoraUnderflow,
            severity,
            Some(first.1),
            None,
            msg,
        ))
    }
}
