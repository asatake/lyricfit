//! fixtures/public の 2 曲を整列し、全形式とオプションの組を指定ディレクトリに書き出す。
//! 歌声合成ソフトで開いて確かめるためのサンプル生成器で、既存のファイルは上書きする。
//!
//! 実行: `cargo run -p lyricfit-core --example export_samples -- <出力ディレクトリ>`

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use lyricfit_core::align::{AlignOptions, LineInput, check_lyrics};
use lyricfit_core::export::{
    AlignedScore, ExportError, ExportSink, ExporterRegistry, ScoreWarning,
};
use lyricfit_core::lang::{Language, LyricsAnalyzer};
use lyricfit_core::melody::{AnalyzeOptions, analyze_smf};
use serde_json::{Value, json};

/// `<dir>/<stem>.<ext>` に書く。stem は書き出しごとに差し替える。
struct DirSink {
    dir: PathBuf,
    stem: String,
}

impl ExportSink for DirSink {
    fn write_file(&mut self, extension: &str, bytes: &[u8]) -> Result<String, ExportError> {
        let path = self.dir.join(format!("{}.{extension}", self.stem));
        std::fs::write(&path, bytes).map_err(|e| ExportError::Io(e.to_string()))?;
        Ok(path.display().to_string())
    }
}

struct Song {
    stem: &'static str,
    language: Language,
    /// 日本語の読みの表記を切り替える意味がある曲か
    japanese_variants: bool,
}

const SONGS: [Song; 2] = [
    Song {
        stem: "furusato",
        language: Language::Ja,
        japanese_variants: true,
    },
    Song {
        stem: "twinkle",
        language: Language::En,
        japanese_variants: false,
    },
];

fn main() -> Result<(), Box<dyn Error>> {
    let Some(out_dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        return Err("出力ディレクトリを引数に指定してください".into());
    };
    std::fs::create_dir_all(&out_dir)?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/public");
    let analyzer = LyricsAnalyzer::new()?;
    let registry = ExporterRegistry::with_builtin();
    let mut sink = DirSink {
        dir: out_dir,
        stem: String::new(),
    };

    for song in &SONGS {
        println!("== {} ==", song.stem);
        let bytes = std::fs::read(fixtures.join(format!("{}.mid", song.stem)))?;
        let melody = analyze_smf(&bytes, &AnalyzeOptions::default())?;
        let text = std::fs::read_to_string(fixtures.join(format!("{}.txt", song.stem)))?;
        let lines = lyric_lines(&text);
        let per_phrase = lines.len() / melody.phrases.len().max(1);
        if melody.phrases.is_empty() || per_phrase * melody.phrases.len() != lines.len() {
            return Err(format!(
                "歌詞 {} 行をフレーズ {} 個に割り当てられません",
                lines.len(),
                melody.phrases.len()
            )
            .into());
        }
        let inputs: Vec<LineInput> = lines
            .chunks(per_phrase)
            .zip(&melody.phrases)
            .map(|(chunk, phrase)| LineInput {
                phrase: phrase.id,
                text: chunk.join(" "),
                language: song.language,
            })
            .collect();
        let result = check_lyrics(&melody, &inputs, &analyzer, &AlignOptions::default())?;

        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for v in &result.violations {
            *counts
                .entry(format!("{:?}/{:?}", v.code, v.severity))
                .or_default() += 1;
        }
        println!(
            "フレーズ {}、違反 {} 件 {counts:?}",
            melody.phrases.len(),
            result.violations.len()
        );

        let score = AlignedScore::from_check(&melody, &result);
        let mut jobs: Vec<(String, &str, Value)> = Vec::new();
        let scripts: &[&str] = if song.japanese_variants {
            &["hiragana", "katakana", "romaji"]
        } else {
            &[]
        };
        for hold in ["extend", "dash", "long_vowel"] {
            if scripts.is_empty() {
                jobs.push((
                    format!("{}-{hold}", song.stem),
                    "musicxml",
                    json!({ "hold": hold }),
                ));
            }
            for script in scripts {
                jobs.push((
                    format!("{}-{script}-{hold}", song.stem),
                    "musicxml",
                    json!({ "japanese": script, "hold": hold }),
                ));
            }
        }
        for hold in ["dash", "long_vowel", "none"] {
            if scripts.is_empty() {
                jobs.push((
                    format!("{}-{hold}", song.stem),
                    "smf-lyrics",
                    json!({ "hold": hold }),
                ));
            }
            for script in scripts {
                jobs.push((
                    format!("{}-{script}-{hold}", song.stem),
                    "smf-lyrics",
                    json!({ "japanese": script, "hold": hold }),
                ));
            }
        }
        if song.japanese_variants {
            jobs.push((
                format!("{}-hiragana-dash-sjis", song.stem),
                "smf-lyrics",
                json!({ "encoding": "shift_jis" }),
            ));
        }
        jobs.push((song.stem.to_string(), "json", Value::Null));
        jobs.push((song.stem.to_string(), "text", Value::Null));

        for (stem, format, opts) in jobs {
            sink.stem = stem;
            let report = registry.export(format, &score, &opts, &mut sink)?;
            for file in &report.files {
                println!("書き出し: {file}");
            }
            for w in &report.warnings {
                println!("  警告 {}", describe(w));
            }
        }
    }
    Ok(())
}

fn describe(w: &ScoreWarning) -> String {
    format!("{:?}: {}", w.code, w.message)
}

fn lyric_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}
