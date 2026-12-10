//! 整列の設定。判定ルールとコスト係数はここで変えられる。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AlignError;

/// 整列の設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AlignOptions {
    /// 2 モーラ載せられる音符に、モーラを 2 つ詰め込むことを許す
    pub allow_pack: bool,
    /// 2 モーラ載せられる音符を半分に分け、モーラを 1 つずつ置くことを許す（リズムが変わる）
    pub allow_split: bool,
    /// 1 音節語の強勢も判定する。CMUdict の 1 音節語の強勢は機能語で揺れが大きい（of は強、the は弱）ため、既定は判定しない
    pub stress_monosyllables: bool,
    pub costs: CostWeights,
}

impl Default for AlignOptions {
    fn default() -> Self {
        Self {
            allow_pack: true,
            allow_split: false,
            stress_monosyllables: false,
            costs: CostWeights::default(),
        }
    }
}

/// コスト係数。すべて 0 以上の有限値。大きいほど、その状態を避ける。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CostWeights {
    /// 通常のモーラに ッ・ン・ー を続けて 1 音符に載せる（カン、ガッ、コー）
    pub pack_special: f64,
    /// 通常のモーラ 2 つを 1 音符に詰め込む
    pub pack: f64,
    /// 1 音符を半分に分けてモーラを 2 つ置く
    pub split: f64,
    /// メリスマ向きの音符で、前のモーラを伸ばす
    pub melisma: f64,
    /// メリスマ向きでない音符で、前のモーラを無理に伸ばす
    pub melisma_forced: f64,
    /// モーラを置かずに音符を余らせる
    pub unused_note: f64,
    /// 音符が足りず、モーラが乗らない
    pub dropped_mora: f64,
    /// 強拍に助詞が乗る
    pub particle_on_strong: f64,
    /// 強拍に ッ・ン・ー が乗る
    pub special_on_strong: f64,
    /// 多音節語の強勢のない音節が強拍に乗る
    pub unstressed_on_strong: f64,
    /// 長い音符の最後に ッ・ン が乗る
    pub closed_on_long: f64,
    /// 語のアクセントの上がり下がりと、旋律の上がり下がりが逆になる
    pub accent_mismatch: f64,
    /// 中拍での強拍系のコストの倍率
    pub medium_beat_factor: f64,
}

impl Default for CostWeights {
    fn default() -> Self {
        Self {
            pack_special: 0.2,
            pack: 2.0,
            split: 3.0,
            melisma: 0.5,
            melisma_forced: 3.0,
            unused_note: 8.0,
            dropped_mora: 8.0,
            particle_on_strong: 1.5,
            special_on_strong: 1.5,
            unstressed_on_strong: 1.5,
            closed_on_long: 1.0,
            accent_mismatch: 0.3,
            medium_beat_factor: 0.5,
        }
    }
}

impl AlignOptions {
    pub fn validate(&self) -> Result<(), AlignError> {
        let c = &self.costs;
        check_non_negative("costs.pack_special", c.pack_special)?;
        check_non_negative("costs.pack", c.pack)?;
        check_non_negative("costs.split", c.split)?;
        check_non_negative("costs.melisma", c.melisma)?;
        check_non_negative("costs.melisma_forced", c.melisma_forced)?;
        check_non_negative("costs.unused_note", c.unused_note)?;
        check_non_negative("costs.dropped_mora", c.dropped_mora)?;
        check_non_negative("costs.particle_on_strong", c.particle_on_strong)?;
        check_non_negative("costs.special_on_strong", c.special_on_strong)?;
        check_non_negative("costs.unstressed_on_strong", c.unstressed_on_strong)?;
        check_non_negative("costs.closed_on_long", c.closed_on_long)?;
        check_non_negative("costs.accent_mismatch", c.accent_mismatch)?;
        check_non_negative("costs.medium_beat_factor", c.medium_beat_factor)?;
        Ok(())
    }
}

fn check_non_negative(name: &str, v: f64) -> Result<(), AlignError> {
    if v.is_finite() && v >= 0.0 {
        Ok(())
    } else {
        Err(AlignError::InvalidOption(format!(
            "{name} は 0 以上の有限値にしてください（指定値: {v}）"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(AlignOptions::default().validate().is_ok());
    }

    #[test]
    fn rejects_nan_and_negative_and_infinite() {
        for bad in [f64::NAN, -0.1, f64::INFINITY] {
            let mut o = AlignOptions::default();
            o.costs.pack = bad;
            let err = o.validate().expect_err("不正な値は拒否されること");
            assert!(err.to_string().contains("costs.pack"));
        }
    }

    #[test]
    fn partial_json_fills_defaults() {
        let o: AlignOptions =
            serde_json::from_str(r#"{"costs":{"pack":5.0}}"#).expect("読めること");
        assert_eq!(o.costs.pack, 5.0);
        assert_eq!(o.costs.split, 3.0);
        assert!(o.allow_pack);
        assert!(!o.stress_monosyllables);
        assert_eq!(o.costs.unstressed_on_strong, 1.5);
    }
}
