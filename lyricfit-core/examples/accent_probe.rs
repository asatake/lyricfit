//! フェーズ 0 のスパイク: jpreprocess から読み、モーラ、アクセント句、アクセント型が取れるかを確かめる。
//!
//! 実行: `cargo run -p lyricfit-core --example accent_probe [文 ...]`
//! 引数を省略すると、design.md のフェーズ 0 に挙げた文と、モーラ種別を見るための追加の文を解析する。
//!
//! 同じ情報を 2 つの経路で取り出し、突き合わせる。
//! - 経路 A: NJD ノード（語単位）。アクセント句の型は、句の先頭ノードの `accent()` に入る。
//! - 経路 B: jlabel のフルコンテキストラベル（音素単位）。音声合成向けに確定した値。

use std::error::Error;
use std::time::Instant;

use jpreprocess::kind::JPreprocessDictionaryKind;
use jpreprocess::{DefaultTokenizer, JPreprocess, SystemDictionaryConfig};

const DEFAULT_SENTENCES: &[&str] = &[
    "雨が降る",
    "飴をなめる",
    "橋を渡る",
    "箸で食べる",
    "ありがとう",
    "今日はいい天気",
    // 以下はモーラ種別（拗音、促音、撥音、長音、外来語の小書き母音）と、数字・英字の扱いを見るための追加
    "学校へ行った",
    "ファンタジーのティーカップ",
    "東京タワーでコーヒー",
    "3時にABCで",
];

/// NJD 経路で組み立てたアクセント句。
struct NjdPhrase {
    surfaces: Vec<String>,
    moras: Vec<String>,
    accent: usize,
}

/// jlabel 経路で組み立てたアクセント句。
struct LabelPhrase {
    mora_count: u8,
    accent_position: u8,
    /// (モーラ内の音素列, relative_accent_position)
    moras: Vec<(String, i8)>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sentences: Vec<&str> = if args.is_empty() {
        DEFAULT_SENTENCES.to_vec()
    } else {
        args.iter().map(String::as_str).collect()
    };

    let t0 = Instant::now();
    let dict = SystemDictionaryConfig::Bundled(JPreprocessDictionaryKind::NaistJdic).load()?;
    let jp = JPreprocess::with_dictionaries(dict, None);
    let load_time = t0.elapsed();

    let t1 = Instant::now();
    for s in &sentences {
        probe(&jp, s)?;
    }
    let analyze_time = t1.elapsed();

    println!("== timing ==");
    println!("dictionary load: {load_time:?}");
    println!("analyze {} sentences: {analyze_time:?}", sentences.len());
    Ok(())
}

fn probe(jp: &JPreprocess<DefaultTokenizer>, text: &str) -> Result<(), Box<dyn Error>> {
    println!("==================== {text} ====================");

    // --- 経路 A: NJD ---
    let mut njd = jp.text_to_njd(text)?;
    njd.preprocess();

    println!("-- NJD nodes --");
    println!("surface\tpos\tread\tpron(moras)\tmora_size\taccent\tchain_flag");
    let mut phrases: Vec<NjdPhrase> = Vec::new();
    for node in &njd.nodes {
        let pron = node.get_pron();
        let moras: Vec<String> = pron.moras().iter().map(ToString::to_string).collect();
        let kinds: Vec<String> = pron
            .moras()
            .iter()
            .map(|m| {
                if m.is_voiced {
                    format!("{:?}", m.mora_enum)
                } else {
                    format!("{:?}(無声)", m.mora_enum)
                }
            })
            .collect();
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t[{}]",
            node.get_string(),
            node.get_pos(),
            node.get_read().unwrap_or("-"),
            moras.join("|"),
            pron.mora_size(),
            pron.accent(),
            node.get_chain_flag(),
            kinds.join(" "),
        );

        // 記号や読めない文字は、モーラ数 0 の読点（ポーズ）になる。jlabel はこれをアクセント句に数えない。
        if pron.mora_size() == 0 {
            continue;
        }
        let starts_new = phrases.is_empty() || node.get_chain_flag() != Some(true);
        if starts_new {
            phrases.push(NjdPhrase {
                surfaces: Vec::new(),
                moras: Vec::new(),
                accent: pron.accent(),
            });
        }
        if let Some(p) = phrases.last_mut() {
            p.surfaces.push(node.get_string().to_string());
            p.moras.extend(moras);
        }
    }

    println!("-- NJD accent phrases --");
    for p in &phrases {
        println!(
            "{}\tmoras={}\ttype={}\t{}",
            p.surfaces.join("+"),
            p.moras.join("|"),
            p.accent,
            hl_pattern(p.moras.len(), p.accent),
        );
    }

    // --- 経路 B: jlabel ---
    let labels = jp.extract_fullcontext(text)?;
    let mut lphrases: Vec<LabelPhrase> = Vec::new();
    let mut last_phrase_key = None;
    let mut last_mora_key = None;
    for label in &labels {
        let (Some(mora), Some(ap), Some(bg)) = (
            label.mora.as_ref(),
            label.accent_phrase_curr.as_ref(),
            label.breath_group_curr.as_ref(),
        ) else {
            continue;
        };
        let phrase_key = (
            bg.breath_group_position_forward,
            ap.accent_phrase_position_forward,
        );
        if last_phrase_key != Some(phrase_key) {
            lphrases.push(LabelPhrase {
                mora_count: ap.mora_count,
                accent_position: ap.accent_position,
                moras: Vec::new(),
            });
            last_phrase_key = Some(phrase_key);
            last_mora_key = None;
        }
        let phoneme = label.phoneme.c.clone().unwrap_or_default();
        let Some(p) = lphrases.last_mut() else {
            continue;
        };
        if last_mora_key == Some(mora.position_forward) {
            if let Some(m) = p.moras.last_mut() {
                m.0.push_str(&phoneme);
            }
        } else {
            p.moras.push((phoneme, mora.relative_accent_position));
            last_mora_key = Some(mora.position_forward);
        }
    }

    println!("-- jlabel accent phrases --");
    for p in &lphrases {
        let moras: Vec<String> = p
            .moras
            .iter()
            .map(|(ph, rel)| format!("{ph}({rel:+})"))
            .collect();
        println!(
            "mora_count={}\taccent_position={}\t{}\t{}",
            p.mora_count,
            p.accent_position,
            moras.join(" "),
            hl_pattern(usize::from(p.mora_count), usize::from(p.accent_position)),
        );
    }

    // --- 照合 ---
    let njd_summary: Vec<(usize, usize)> = phrases
        .iter()
        .filter(|p| !p.moras.is_empty())
        .map(|p| (p.moras.len(), p.accent))
        .collect();
    let label_summary: Vec<(usize, usize)> = lphrases
        .iter()
        .map(|p| (usize::from(p.mora_count), usize::from(p.accent_position)))
        .collect();
    // jlabel（OpenJTalk の jpcommon）は平板型 0 を accent_position = mora_count で表すため、
    // 0 を句のモーラ数に置き換えてから比べる。この表現では、句末で下がる尾高型と平板型を区別できない。
    let njd_as_label: Vec<(usize, usize)> = njd_summary
        .iter()
        .map(|&(n, acc)| (n, if acc == 0 { n } else { acc }))
        .collect();
    let verdict = if njd_as_label == label_summary {
        "一致（平板型を正規化して比較）"
    } else {
        "不一致"
    };
    println!("-- check (mora_count, accent) --");
    println!("NJD:    {njd_summary:?}");
    println!("jlabel: {label_summary:?}");
    println!("=> {verdict}");
    Ok(())
}

/// 東京式アクセントの高低パターン。型 0 は平板、型 n は n モーラ目の直後で下がる。
fn hl_pattern(mora_count: usize, accent: usize) -> String {
    (1..=mora_count)
        .map(|i| {
            let high = match accent {
                0 => i != 1 || mora_count == 1,
                1 => i == 1,
                n => i != 1 && i <= n,
            };
            if high { 'H' } else { 'L' }
        })
        .collect()
}
