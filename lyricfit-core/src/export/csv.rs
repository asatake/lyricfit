//! 音符 1 つを 1 行にした CSV。

use serde_json::Value;

use super::{
    AlignedScore, Capability, ExportError, ExportReport, ExportSink, ExportStatus, Exporter,
    ExporterInfo, NoOptions, kind_str, lang_str, options_schema, parse_options,
    warnings_with_omitted,
};

const HEADER: &str = "phrase,idx,tick,dur,pitch,kind,surface,reading,syllabic,lang";

pub struct CsvExporter;

impl Exporter for CsvExporter {
    fn id(&self) -> &'static str {
        "csv"
    }

    fn info(&self) -> ExporterInfo {
        ExporterInfo {
            id: self.id().to_string(),
            display_name: "CSV（音符ごとの表）".to_string(),
            extensions: vec!["csv".to_string()],
            capabilities: vec![
                Capability::PerNoteLyrics,
                Capability::HoldNotation,
                Capability::Syllabic,
            ],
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
        let file = sink.write_file("csv", render(score).as_bytes())?;
        Ok(ExportReport {
            files: vec![file],
            warnings: warnings_with_omitted(score, &omitted(score)),
        })
    }
}

/// 音符ごとの列に収まらない、曲全体の情報。
fn omitted(score: &AlignedScore) -> Vec<&'static str> {
    let mut out = vec!["ppq"];
    if !score.tempo.is_empty() {
        out.push("テンポ");
    }
    if !score.time_signatures.is_empty() {
        out.push("拍子");
    }
    out
}

/// 改行は LF。表計算ソフトや各言語の CSV 読み込みが LF を受け付けるため、RFC 4180 の CRLF には揃えない。
fn render(score: &AlignedScore) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for n in &score.notes {
        let (kind, surface, reading, syllabic, lang) = match &n.lyric {
            Some(l) => (
                kind_str(l.kind),
                l.surface.as_str(),
                l.reading.as_str(),
                l.syllabic.map_or("", |s| s.as_str()),
                lang_str(l.lang),
            ),
            None => ("", "", "", "", ""),
        };
        let fields = [
            n.phrase.to_string(),
            n.idx.to_string(),
            n.tick.to_string(),
            n.dur.to_string(),
            n.pitch.to_string(),
            kind.to_string(),
            quote(surface),
            quote(reading),
            syllabic.to_string(),
            lang.to_string(),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

fn quote(field: &str) -> String {
    // 歌詞は外から来る文字列なので、表計算ソフトで開いたときに数式として実行されないよう、
    // 数式の先頭になりうる文字で始まる欄は ' を前に付けて文字列として扱わせる（OWASP の推奨）
    let field = if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{field}")
    } else {
        field.to_string()
    };
    if field.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::MemorySink;
    use crate::export::testutil::sample_score;

    #[test]
    fn output_matches_snapshot() {
        let mut sink = MemorySink::default();
        CsvExporter
            .export(&sample_score(), &Value::Null, &mut sink)
            .expect("書き出せること");
        insta::assert_snapshot!(String::from_utf8(sink.files[0].1.clone()).expect("UTF-8"));
    }

    #[test]
    fn fields_are_quoted_per_rfc4180() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("a,b"), "\"a,b\"");
        assert_eq!(quote("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(quote("a\nb"), "\"a\nb\"");
        assert_eq!(quote("a\rb"), "\"a\rb\"");
    }

    #[test]
    fn fields_that_could_start_a_formula_are_escaped() {
        assert_eq!(quote("=1+1"), "'=1+1");
        assert_eq!(quote("+x"), "'+x");
        assert_eq!(quote("-x"), "'-x");
        assert_eq!(quote("@x"), "'@x");
        assert_eq!(quote("=A1,B1"), "\"'=A1,B1\"");
        assert_eq!(quote("a=b"), "a=b");
    }

    #[test]
    fn note_without_lyric_has_empty_fields() {
        let out = render(&sample_score());
        let last = out.lines().last().expect("行があること");
        assert_eq!(last, "1,2,2880,480,60,,,,,");
    }
}
