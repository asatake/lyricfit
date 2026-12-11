//! ツール本体。同期の純関数にして、サーバー層は `spawn_blocking` で呼ぶだけにする。
//!
//! エラーは利用者が読んで直せる日本語の文字列で返す。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lyricfit_core::align::{self, AlignOptions, CheckResult, LineInput};
use lyricfit_core::export::{AlignedScore, ExportError, ExportSink, ExporterRegistry};
use lyricfit_core::lang::LyricsAnalyzer;
use lyricfit_core::melody::{self, AnalyzeOptions, Melody};

use crate::params::{
    AnalyzeParams, CheckParams, ExportOutput, ExportParams, ListFormatsOutput, MelodySource,
};

const DEFAULT_FILE_STEM: &str = "lyricfit";

pub fn analyze(params: AnalyzeParams) -> Result<Melody, String> {
    let options = params.options.unwrap_or_default();
    analyze_file(&params.midi_path, &options)
}

pub fn check(analyzer: &LyricsAnalyzer, params: CheckParams) -> Result<CheckResult, String> {
    let melody = resolve_melody(params.source)?;
    let options = params.options.unwrap_or_default();
    let mut result = run_check(analyzer, &melody, &params.lines, &options)?;
    let missing = align::check_required_phrases(&params.lines, &params.must_include)
        .map_err(|e| format!("必須フレーズを確認できません: {e}"))?;
    // total_cost は整列のコストなので、必須フレーズの違反では変えない
    result.violations.extend(missing);
    Ok(result)
}

pub fn list_formats(registry: &ExporterRegistry) -> ListFormatsOutput {
    ListFormatsOutput {
        formats: registry.list(),
    }
}

pub fn export(
    analyzer: &LyricsAnalyzer,
    registry: &ExporterRegistry,
    params: ExportParams,
) -> Result<ExportOutput, String> {
    // 重い処理の前に、利用者が直せる入力の誤りを先に返す
    if registry.get(&params.format).is_none() {
        let ids: Vec<String> = registry.list().into_iter().map(|i| i.id).collect();
        return Err(format!(
            "書き出し形式「{}」は登録されていません。使える形式: {}",
            params.format,
            ids.join(", ")
        ));
    }
    let stem = params.file_stem.as_deref().unwrap_or(DEFAULT_FILE_STEM);
    validate_file_stem(stem)?;

    let melody = resolve_melody(params.source)?;
    let options = params.options.unwrap_or_default();
    let result = run_check(analyzer, &melody, &params.lines, &options)?;
    let score = AlignedScore::from_check(&melody, &result);

    let mut sink = DirSink {
        dir: PathBuf::from(&params.output_dir),
        stem: stem.to_string(),
        overwrite: params.overwrite,
    };
    let format_options = params
        .format_options
        .unwrap_or_else(|| serde_json::json!({}));
    let report = registry
        .export(&params.format, &score, &format_options, &mut sink)
        .map_err(|e| e.to_string())?;
    Ok(ExportOutput {
        files: report.files,
        warnings: report.warnings,
    })
}

/// ボーカル 1 曲の SMF は数百 KB に収まる。誤って大きなファイルを指したときに全体を読み込まないための上限
const MAX_MIDI_BYTES: u64 = 16 * 1024 * 1024;

fn analyze_file(path: &str, options: &AnalyzeOptions) -> Result<Melody, String> {
    // FIFO やデバイスを指すと、読み込みが終わらずにツールの呼び出しが止まるため、通常のファイルだけを読む
    let meta =
        fs::metadata(path).map_err(|e| format!("MIDI ファイル「{path}」を読めません: {e}"))?;
    if !meta.is_file() {
        return Err(format!(
            "「{path}」は通常のファイルではありません。MIDI ファイルのパスを指定してください"
        ));
    }
    let file =
        fs::File::open(path).map_err(|e| format!("MIDI ファイル「{path}」を読めません: {e}"))?;
    let mut data = Vec::new();
    file.take(MAX_MIDI_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("MIDI ファイル「{path}」を読めません: {e}"))?;
    if data.len() as u64 > MAX_MIDI_BYTES {
        return Err(format!(
            "MIDI ファイル「{path}」が大きすぎます（上限 {} MiB）。ボーカルのトラックだけを書き出してください",
            MAX_MIDI_BYTES / 1024 / 1024
        ));
    }
    melody::analyze_smf(&data, options)
        .map_err(|e| format!("MIDI ファイル「{path}」を解析できません: {e}"))
}

fn resolve_melody(source: MelodySource) -> Result<Melody, String> {
    match (source.midi_path, source.melody) {
        (Some(_), Some(_)) => {
            Err("midi_path と melody は同時に指定できません。どちらか 1 つにしてください".into())
        }
        (None, None) => Err("midi_path か melody のどちらかを指定してください".into()),
        (Some(path), None) => analyze_file(&path, &source.analyze_options.unwrap_or_default()),
        (None, Some(melody)) => {
            if source.analyze_options.is_some() {
                return Err(
                    "analyze_options は midi_path と一緒にだけ指定できます。melody は解析済みのため、設定は使われません"
                        .into(),
                );
            }
            Ok(melody)
        }
    }
}

fn run_check(
    analyzer: &LyricsAnalyzer,
    melody: &Melody,
    lines: &[LineInput],
    options: &AlignOptions,
) -> Result<CheckResult, String> {
    align::check_lyrics(melody, lines, analyzer, options)
        .map_err(|e| format!("歌詞を確認できません: {e}"))
}

fn validate_file_stem(stem: &str) -> Result<(), String> {
    if stem.is_empty() {
        return Err("file_stem が空です".into());
    }
    if stem.contains(['/', '\\', '\0']) || stem.contains("..") {
        return Err(format!(
            "file_stem「{stem}」にはパス区切りや「..」を含められません。出力先は output_dir で指定してください"
        ));
    }
    Ok(())
}

/// `dir/stem.ext` に書く書き出し先。
struct DirSink {
    dir: PathBuf,
    stem: String,
    overwrite: bool,
}

impl DirSink {
    fn target(&self, extension: &str) -> PathBuf {
        self.dir.join(format!("{}.{extension}", self.stem))
    }
}

impl ExportSink for DirSink {
    fn write_file(&mut self, extension: &str, bytes: &[u8]) -> Result<String, ExportError> {
        let path = self.target(extension);
        fs::create_dir_all(&self.dir).map_err(|e| io_error(&self.dir, &e))?;
        // リンク先の別のファイルを上書きしないよう、シンボリックリンクには書かない
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(ExportError::Io(format!(
                "「{}」はシンボリックリンクのため書けません。file_stem か output_dir を変えてください",
                path.display()
            )));
        }
        // 組み込みの形式は 1 回の書き出しで 1 ファイルだけなので、ファイルごとの判定で足りる。
        // 複数ファイルの形式を足すときは、全ファイルの存在確認を先に済ませる形へ変える
        if self.overwrite {
            // 上の確認の後にリンクへ差し替えられても、その先を書き換えないよう、
            // 一時ファイルに書いてから rename で置き換える（rename はリンク自体を置き換える）
            // 同じ出力先への書き出しが同時に走っても衝突しないよう、呼び出しごとに名前を変える
            let tmp = self.dir.join(format!(
                ".{}.{extension}.{}-{}.tmp",
                self.stem,
                std::process::id(),
                TMP_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            // 作れなかった一時ファイルは他の処理のものかもしれないので、消すのは作れた後だけにする
            write_new(&tmp, bytes).map_err(|e| io_error(&path, &e))?;
            if let Err(e) = fs::rename(&tmp, &path) {
                let _ = fs::remove_file(&tmp);
                return Err(io_error(&path, &e));
            }
        } else {
            // create_new（O_EXCL）は既存のファイルもリンクも開かないため、
            // 存在確認と書き込みの間に作られたファイルも上書きしない
            write_new(&path, bytes).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    ExportError::Io(format!(
                        "「{}」は既にあります。上書きするなら overwrite を true に、残すなら file_stem を変えてください",
                        path.display()
                    ))
                } else {
                    io_error(&path, &e)
                }
            })?;
        }
        Ok(path.display().to_string())
    }
}

/// 一時ファイル名の連番。プロセス ID だけでは、同じプロセス内の同時の書き出しを区別できない。
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 新規に作って書く。書き込みに失敗したら、作ったファイルを消して不完全な出力を残さない。
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

fn io_error(path: &Path, e: &std::io::Error) -> ExportError {
    ExportError::Io(format!("「{}」に書けません: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use lyricfit_core::align::{RequiredPhrase, ViolationCode};
    use lyricfit_core::lang::Language;
    use midly::num::{u4, u7, u15, u24, u28};
    use midly::{
        Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    };

    use super::*;

    /// 8 分音符 6 つ、2 分休符、4 分音符 4 つ（フレーズ 2 つ）の SMF。
    fn sample_smf() -> Vec<u8> {
        let mut track = vec![
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(500_000))),
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
            },
        ];
        let mut notes: Vec<(u32, u32)> = vec![(0, 240)];
        notes.extend(std::iter::repeat_n((0, 240), 5));
        notes.push((960, 480));
        notes.extend(std::iter::repeat_n((0, 480), 3));
        for (rest, dur) in notes {
            track.push(TrackEvent {
                delta: u28::new(rest),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: MidiMessage::NoteOn {
                        key: u7::new(60),
                        vel: u7::new(80),
                    },
                },
            });
            track.push(TrackEvent {
                delta: u28::new(dur),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: MidiMessage::NoteOff {
                        key: u7::new(60),
                        vel: u7::new(0),
                    },
                },
            });
        }
        track.push(TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        let smf = Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(u15::new(480))),
            tracks: vec![track],
        };
        let mut out = Vec::new();
        smf.write_std(&mut out).expect("SMF を書ける");
        out
    }

    fn write_sample(dir: &Path) -> String {
        let path = dir.join("v.mid");
        fs::write(&path, sample_smf()).expect("書ける");
        path.display().to_string()
    }

    fn sample_melody(dir: &Path) -> Melody {
        analyze(AnalyzeParams {
            midi_path: write_sample(dir),
            options: None,
        })
        .expect("解析できる")
    }

    fn line(phrase: u32, text: &str) -> LineInput {
        LineInput {
            phrase,
            text: text.into(),
            language: Language::Ja,
        }
    }

    fn check_params(source: MelodySource) -> CheckParams {
        CheckParams {
            source,
            lines: vec![line(0, "あめをわたす")],
            must_include: vec![],
            options: None,
        }
    }

    fn export_params(source: MelodySource, dir: &Path) -> ExportParams {
        ExportParams {
            source,
            lines: vec![line(0, "あめをわたす")],
            options: None,
            format: "csv".into(),
            format_options: None,
            output_dir: dir.join("out").display().to_string(),
            file_stem: None,
            overwrite: false,
        }
    }

    fn path_source(dir: &Path) -> MelodySource {
        MelodySource {
            midi_path: Some(write_sample(dir)),
            ..Default::default()
        }
    }

    #[test]
    fn sample_has_two_phrases() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(sample_melody(dir.path()).phrases.len(), 2);
    }

    #[test]
    fn midi_path_and_melody_are_exclusive() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let melody = sample_melody(dir.path());

        let both = MelodySource {
            midi_path: Some(write_sample(dir.path())),
            melody: Some(melody.clone()),
            analyze_options: None,
        };
        let err = check(&analyzer, check_params(both)).unwrap_err();
        assert!(err.contains("同時に指定できません"), "{err}");

        let neither = MelodySource::default();
        let err = check(&analyzer, check_params(neither)).unwrap_err();
        assert!(err.contains("どちらかを指定"), "{err}");

        let with_options = MelodySource {
            melody: Some(melody.clone()),
            analyze_options: Some(AnalyzeOptions::default()),
            ..Default::default()
        };
        let err = check(&analyzer, check_params(with_options)).unwrap_err();
        assert!(err.contains("analyze_options"), "{err}");

        let ok = MelodySource {
            melody: Some(melody),
            ..Default::default()
        };
        assert!(check(&analyzer, check_params(ok)).is_ok());
    }

    #[test]
    fn missing_midi_file_names_the_path() {
        let err = analyze(AnalyzeParams {
            midi_path: "/nonexistent/x.mid".into(),
            options: None,
        })
        .unwrap_err();
        assert!(err.contains("/nonexistent/x.mid"), "{err}");
        assert!(err.contains("読めません"), "{err}");
    }

    #[test]
    fn midi_path_must_be_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let err = analyze(AnalyzeParams {
            midi_path: dir.path().display().to_string(),
            options: None,
        })
        .unwrap_err();
        assert!(err.contains("通常のファイルではありません"), "{err}");
    }

    #[test]
    fn unknown_phrase_is_reported_in_japanese() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut params = check_params(path_source(dir.path()));
        params.lines = vec![line(9, "あ")];
        let err = check(&analyzer, params).unwrap_err();
        assert!(err.contains("フレーズ 9 が見つかりません"), "{err}");
    }

    #[test]
    fn required_phrase_violation_is_appended_without_changing_cost() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let base = check(&analyzer, check_params(path_source(dir.path()))).unwrap();

        let mut params = check_params(path_source(dir.path()));
        params.must_include = vec![RequiredPhrase {
            text: "そら".into(),
            phrase: None,
        }];
        let result = check(&analyzer, params).unwrap();
        assert_eq!(result.total_cost, base.total_cost);
        assert_eq!(result.violations.len(), base.violations.len() + 1);
        assert_eq!(
            result.violations.last().map(|v| v.code),
            Some(ViolationCode::MissingRequiredPhrase)
        );
    }

    #[test]
    fn unknown_format_lists_available_ids() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let registry = ExporterRegistry::with_builtin();
        let dir = tempfile::tempdir().unwrap();
        let mut params = export_params(path_source(dir.path()), dir.path());
        params.format = "midi".into();
        let err = export(&analyzer, &registry, params).unwrap_err();
        assert!(err.contains("「midi」"), "{err}");
        assert!(
            err.contains("csv, json, musicxml, smf-lyrics, text"),
            "{err}"
        );
    }

    #[test]
    fn bad_file_stem_is_rejected() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let registry = ExporterRegistry::with_builtin();
        let dir = tempfile::tempdir().unwrap();
        for stem in ["", "a/b", "..", "a\\b", "x..y"] {
            let mut params = export_params(path_source(dir.path()), dir.path());
            params.file_stem = Some(stem.into());
            let err = export(&analyzer, &registry, params).unwrap_err();
            assert!(err.contains("file_stem"), "{stem}: {err}");
        }
        assert!(!dir.path().join("out").exists());
    }

    #[test]
    fn export_refuses_to_overwrite_unless_asked() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let registry = ExporterRegistry::with_builtin();
        let dir = tempfile::tempdir().unwrap();

        let first = export(
            &analyzer,
            &registry,
            export_params(path_source(dir.path()), dir.path()),
        )
        .unwrap();
        assert_eq!(first.files.len(), 1);
        assert!(
            first.files[0].ends_with("lyricfit.csv"),
            "{:?}",
            first.files
        );
        assert!(Path::new(&first.files[0]).exists());

        let err = export(
            &analyzer,
            &registry,
            export_params(path_source(dir.path()), dir.path()),
        )
        .unwrap_err();
        assert!(err.contains("overwrite"), "{err}");

        let mut params = export_params(path_source(dir.path()), dir.path());
        params.overwrite = true;
        assert!(export(&analyzer, &registry, params).is_ok());
    }

    #[test]
    fn concurrent_overwrites_of_the_same_file_all_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().to_path_buf();
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let out = out.clone();
                std::thread::spawn(move || {
                    let mut sink = DirSink {
                        dir: out,
                        stem: "same".into(),
                        overwrite: true,
                    };
                    (0..20)
                        .map(|i| sink.write_file("csv", format!("{t}-{i}").as_bytes()))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            for r in h.join().unwrap() {
                assert!(r.is_ok(), "{r:?}");
            }
        }
        let names: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("same.csv")]);
    }

    #[cfg(unix)]
    #[test]
    fn export_refuses_to_write_through_a_symlink() {
        let analyzer = LyricsAnalyzer::new().unwrap();
        let registry = ExporterRegistry::with_builtin();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, out.join("lyricfit.csv")).unwrap();

        let mut params = export_params(path_source(dir.path()), dir.path());
        params.overwrite = true;
        let err = export(&analyzer, &registry, params).unwrap_err();
        assert!(err.contains("シンボリックリンク"), "{err}");
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    }

    #[test]
    fn list_formats_is_sorted_by_id() {
        let registry = ExporterRegistry::with_builtin();
        let ids: Vec<String> = list_formats(&registry)
            .formats
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, ["csv", "json", "musicxml", "smf-lyrics", "text"]);
    }
}
