//! フレーズごとに表記と音符ごとの読みを並べた、人が読むためのテキスト。

use serde_json::Value;

use crate::align::SegmentKind;
use crate::lang::Language;

use super::{
    AlignedNote, AlignedScore, Capability, ExportError, ExportReport, ExportSink, ExportStatus,
    Exporter, ExporterInfo, NoOptions, options_schema, parse_options, warnings_with_omitted,
};

const HOLD: &str = "ー";
const SPLIT_CONTINUATION: &str = "+";
const EMPTY: &str = "_";

pub struct TextExporter;

impl Exporter for TextExporter {
    fn id(&self) -> &'static str {
        "text"
    }

    fn info(&self) -> ExporterInfo {
        ExporterInfo {
            id: self.id().to_string(),
            display_name: "テキスト（歌詞カード）".to_string(),
            extensions: vec!["txt".to_string()],
            capabilities: vec![Capability::PerNoteLyrics, Capability::HoldNotation],
            options: options_schema::<NoOptions>(),
            status: ExportStatus::Stable,
        }
    }

    fn export(
        &self,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError> {
        let _: NoOptions = parse_options(opts)?;
        let file = sink.write_file("txt", render(score).as_bytes())?;
        Ok(ExportReport {
            files: vec![file],
            warnings: warnings_with_omitted(score, &omitted(score)),
        })
    }
}

/// 歌詞カードに載せない情報。
fn omitted(score: &AlignedScore) -> Vec<&'static str> {
    let mut out = Vec::new();
    if !score.notes.is_empty() {
        out.extend(["tick", "長さ", "音高"]);
    }
    if score
        .notes
        .iter()
        .any(|n| n.lyric.as_ref().is_some_and(|l| l.syllabic.is_some()))
    {
        out.push("syllabic");
    }
    if !score.tempo.is_empty() {
        out.push("テンポ");
    }
    if !score.time_signatures.is_empty() {
        out.push("拍子");
    }
    out
}

fn render(score: &AlignedScore) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < score.notes.len() {
        let phrase = score.notes[i].phrase;
        let end = score.notes[i..]
            .iter()
            .position(|n| n.phrase != phrase)
            .map_or(score.notes.len(), |p| i + p);
        out.push_str(&render_phrase(&score.notes[i..end]));
        i = end;
    }
    out
}

fn render_phrase(notes: &[AlignedNote]) -> String {
    let first = &notes[0];
    let mut surface = String::new();
    for l in notes.iter().filter_map(|n| n.lyric.as_ref()) {
        if l.surface.is_empty() {
            continue;
        }
        // 英語は語の間に空白がないと読めない
        if l.lang == Language::En && !surface.is_empty() {
            surface.push(' ');
        }
        surface.push_str(&l.surface);
    }
    let readings: Vec<&str> = notes
        .iter()
        .map(|n| match &n.lyric {
            Some(l) => match l.kind {
                SegmentKind::Normal => l.reading.as_str(),
                SegmentKind::Hold => HOLD,
                SegmentKind::SplitContinuation => SPLIT_CONTINUATION,
                SegmentKind::Rest => EMPTY,
            },
            None => EMPTY,
        })
        .collect();
    format!(
        "[phrase {} | bar {}]\n{}\n{}\n\n",
        first.phrase,
        first.bar,
        surface,
        readings.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::MemorySink;
    use crate::export::testutil::sample_score;

    #[test]
    fn output_matches_snapshot() {
        let mut sink = MemorySink::default();
        TextExporter
            .export(&sample_score(), &Value::Null, &mut sink)
            .expect("書き出せること");
        assert_eq!(sink.files[0].0, "txt");
        insta::assert_snapshot!(String::from_utf8(sink.files[0].1.clone()).expect("UTF-8"));
    }

    #[test]
    fn markers_for_hold_split_rest_and_missing_lyric() {
        let out = render(&sample_score());
        assert!(out.contains("そ ら ー _\n"));
        assert!(out.contains("あ + _\n"));
    }
}
