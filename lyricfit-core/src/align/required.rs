//! 必須フレーズ（歌詞のどこかに入れたい言葉）の照合。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{AlignError, LineInput, Severity, Violation, ViolationCode};

/// 歌詞に入れたい言葉の指定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RequiredPhrase {
    /// 含めたい言葉。空白は無視し、英字は大小を区別しない
    pub text: String,
    /// 指定すると、そのフレーズの行だけを調べる。省略時は渡した行すべて
    #[serde(default)]
    pub phrase: Option<u32>,
}

/// 必須フレーズが行に含まれるかを調べ、含まれないものを違反として返す。
pub fn check_required_phrases(
    lines: &[LineInput],
    required: &[RequiredPhrase],
) -> Result<Vec<Violation>, AlignError> {
    let normalized: Vec<(u32, String)> = lines
        .iter()
        .map(|l| (l.phrase, normalize(&l.text)))
        .collect();
    let mut out = Vec::new();
    for req in required {
        let needle = normalize(&req.text);
        if needle.is_empty() {
            return Err(AlignError::InvalidOption(
                "必須フレーズの text が空です".to_string(),
            ));
        }
        let message = match req.phrase {
            Some(p) => match normalized.iter().find(|(id, _)| *id == p) {
                None => Some(format!(
                    "必須フレーズ「{}」を調べるフレーズ {p} の行が渡されていません。",
                    req.text
                )),
                Some((_, hay)) if !hay.contains(&needle) => Some(format!(
                    "必須フレーズ「{}」が、フレーズ {p} の行に含まれていません。",
                    req.text
                )),
                Some(_) => None,
            },
            None if !normalized.iter().any(|(_, hay)| hay.contains(&needle)) => Some(format!(
                "必須フレーズ「{}」が、渡した行のどこにも見つかりません。",
                req.text
            )),
            None => None,
        };
        if let Some(message_ja) = message {
            out.push(Violation {
                code: ViolationCode::MissingRequiredPhrase,
                severity: Severity::Error,
                phrase: req.phrase,
                note_idx: None,
                mora_idx: None,
                message_ja,
            });
        }
    }
    Ok(out)
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Language;

    fn line(phrase: u32, text: &str) -> LineInput {
        LineInput {
            phrase,
            text: text.to_string(),
            language: Language::Ja,
        }
    }

    fn req(text: &str, phrase: Option<u32>) -> RequiredPhrase {
        RequiredPhrase {
            text: text.to_string(),
            phrase,
        }
    }

    #[test]
    fn found_phrase_yields_no_violation() {
        let lines = [line(0, "あおい そらに")];
        let v = check_required_phrases(&lines, &[req("そら", None)]).expect("照合できること");
        assert!(v.is_empty());
    }

    #[test]
    fn whitespace_including_fullwidth_and_case_are_ignored() {
        let lines = [line(0, "Shine　on me")];
        let v = check_required_phrases(&lines, &[req("shine ON", None)]).expect("照合できること");
        assert!(v.is_empty());
    }

    #[test]
    fn missing_anywhere_has_no_phrase() {
        let lines = [line(0, "あおい"), line(1, "そら")];
        let v = check_required_phrases(&lines, &[req("うみ", None)]).expect("照合できること");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].code, ViolationCode::MissingRequiredPhrase);
        assert_eq!(v[0].severity, Severity::Error);
        assert_eq!(v[0].phrase, None);
        assert!(v[0].message_ja.contains("どこにも"));
    }

    #[test]
    fn phrase_scope_checks_only_that_line() {
        let lines = [line(0, "あおい"), line(1, "そら")];
        let v = check_required_phrases(&lines, &[req("そら", Some(0)), req("そら", Some(1))])
            .expect("照合できること");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].phrase, Some(0));
    }

    #[test]
    fn phrase_scope_without_line_is_a_violation() {
        let lines = [line(0, "あおい")];
        let v = check_required_phrases(&lines, &[req("そら", Some(3))]).expect("照合できること");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].phrase, Some(3));
        assert!(
            v[0].message_ja
                .contains("フレーズ 3 の行が渡されていません")
        );
    }

    #[test]
    fn blank_text_is_rejected() {
        let lines = [line(0, "あおい")];
        let err = check_required_phrases(&lines, &[req(" 　", None)]).unwrap_err();
        assert!(matches!(err, AlignError::InvalidOption(_)));
    }
}
