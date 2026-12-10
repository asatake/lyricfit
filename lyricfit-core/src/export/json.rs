//! `AlignedScore` をそのまま JSON にする形式。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    AlignedScore, Capability, ExportError, ExportReport, ExportSink, ExportStatus, Exporter,
    ExporterInfo, options_schema, parse_options,
};

/// json 形式のオプション。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct JsonOptions {
    /// 整形して書く。省略時は true
    pub pretty: bool,
}

impl Default for JsonOptions {
    fn default() -> Self {
        Self { pretty: true }
    }
}

pub struct JsonExporter;

impl Exporter for JsonExporter {
    fn id(&self) -> &'static str {
        "json"
    }

    fn info(&self) -> ExporterInfo {
        ExporterInfo {
            id: self.id().to_string(),
            display_name: "JSON（AlignedScore）".to_string(),
            extensions: vec!["json".to_string()],
            capabilities: vec![
                Capability::PerNoteLyrics,
                Capability::HoldNotation,
                Capability::Syllabic,
                Capability::TempoMap,
            ],
            options: options_schema::<JsonOptions>(),
            status: ExportStatus::Stable,
        }
    }

    fn export(
        &self,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError> {
        let opts: JsonOptions = parse_options(opts)?;
        let bytes = if opts.pretty {
            serde_json::to_vec_pretty(score)
        } else {
            serde_json::to_vec(score)
        }
        .map_err(|e| ExportError::Serialize(e.to_string()))?;
        let file = sink.write_file("json", &bytes)?;
        Ok(ExportReport {
            files: vec![file],
            warnings: score.warnings.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::MemorySink;
    use crate::export::testutil::sample_score;
    use serde_json::json;

    fn run(opts: &Value) -> String {
        let mut sink = MemorySink::default();
        JsonExporter
            .export(&sample_score(), opts, &mut sink)
            .expect("書き出せること");
        assert_eq!(sink.files[0].0, "json");
        String::from_utf8(sink.files[0].1.clone()).expect("UTF-8 であること")
    }

    #[test]
    fn pretty_output_matches_snapshot() {
        insta::assert_snapshot!(run(&Value::Null));
    }

    #[test]
    fn compact_is_a_single_line_and_round_trips() {
        let out = run(&json!({"pretty": false}));
        assert!(!out.contains('\n'));
        let back: AlignedScore = serde_json::from_str(&out).expect("読み戻せること");
        assert_eq!(back, sample_score());
    }
}
