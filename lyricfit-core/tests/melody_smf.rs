//! SMF からフレーズまでの結合テスト。

mod common;

use common::{SmfBuilder, TrackBuilder};
use lyricfit_core::melody::{
    AnalyzeOptions, BeatStrength, Melody, MelodyError, MeterPattern, TempoChange,
    TimeSignatureChange, TrackSelector, WarningCode, analyze_smf,
};
use midly::Format;

const PPQ: u16 = 480;

fn analyze(bytes: &[u8]) -> Melody {
    analyze_smf(bytes, &AnalyzeOptions::default()).unwrap()
}

fn codes(m: &Melody) -> Vec<WarningCode> {
    m.warnings.iter().map(|w| w.code).collect()
}

fn single_track(track: TrackBuilder) -> Vec<u8> {
    SmfBuilder::new(Format::SingleTrack, PPQ)
        .track(track)
        .build()
}

fn simple_track() -> TrackBuilder {
    TrackBuilder::new().note(0, 480, 60).note(480, 480, 62)
}

/// 自作の旋律。4/4 の 4 小節のあと、テンポが変わり 3/4 になる。
/// 休符でのフレーズ分割、小節をまたぐ食い、ゴーストノートを含む。
fn original_melody() -> Vec<u8> {
    let conductor = TrackBuilder::new()
        .name("Conductor")
        .tempo_micros(0, 600_000)
        .time_sig(0, 4, 2)
        .tempo_micros(7680, 480_000)
        .time_sig(7680, 3, 2);
    let vocal = TrackBuilder::new()
        .name("Vocal")
        // 1 小節目
        .note(0, 480, 64)
        .note(100, 10, 90)
        .note(480, 480, 67)
        .note(960, 240, 69)
        .note(1200, 240, 67)
        .note(1440, 480, 64)
        // 2 小節目。このあと 2 拍の休符
        .note(1920, 960, 62)
        // 3 小節目。最後の音は 4 小節目の頭を八分音符手前から先取りする
        .note(3840, 480, 67)
        .note(4320, 480, 69)
        .note(4800, 480, 72)
        .note(5280, 240, 71)
        .note(5520, 720, 72)
        // 4 小節目
        .note(6240, 480, 69)
        .note(6720, 480, 67)
        .note(7200, 480, 64)
        // 5 小節目（3/4）。頭に 1 拍の休符
        .note(8160, 480, 62)
        .note(8640, 480, 64)
        // 6 小節目
        .note(9120, 1440, 65)
        // 7 小節目
        .note(10560, 240, 65)
        .note(10800, 240, 64)
        .note(11040, 480, 62)
        .note(11520, 480, 60)
        // 8 小節目。頭に 2 拍の休符
        .note(12960, 480, 67);
    SmfBuilder::new(Format::Parallel, PPQ)
        .track(conductor)
        .track(vocal)
        .build()
}

#[test]
fn original_melody_matches_snapshot() {
    let melody = analyze(&original_melody());
    insta::assert_json_snapshot!(melody);
}

#[test]
fn tempo_and_time_signature_changes_are_reported() {
    let track = simple_track()
        .tempo_micros(0, 500_000)
        .tempo_micros(1920, 400_000)
        .time_sig(0, 4, 2)
        .time_sig(3840, 3, 2);
    let m = analyze(&single_track(track));
    assert_eq!(
        m.tempo,
        vec![
            TempoChange {
                tick: 0,
                bpm: 120.0
            },
            TempoChange {
                tick: 1920,
                bpm: 150.0
            }
        ]
    );
    assert_eq!(
        m.time_signatures,
        vec![
            TimeSignatureChange {
                tick: 0,
                num: 4,
                den: 4
            },
            TimeSignatureChange {
                tick: 3840,
                num: 3,
                den: 4
            }
        ]
    );
    assert_eq!(m.ppq, PPQ);
}

#[test]
fn missing_tempo_and_time_signature_default_to_120_bpm_and_4_4() {
    let m = analyze(&single_track(simple_track()));
    assert_eq!(
        m.tempo,
        vec![TempoChange {
            tick: 0,
            bpm: 120.0
        }]
    );
    assert_eq!(
        m.time_signatures,
        vec![TimeSignatureChange {
            tick: 0,
            num: 4,
            den: 4
        }]
    );
}

#[test]
fn tempo_in_a_separate_conductor_track_is_picked_up() {
    let bytes = SmfBuilder::new(Format::Parallel, PPQ)
        .track(
            TrackBuilder::new()
                .tempo_micros(0, 750_000)
                .time_sig(0, 6, 3),
        )
        .track(simple_track())
        .build();
    let m = analyze(&bytes);
    assert_eq!(m.tempo[0].bpm, 80.0);
    assert_eq!(m.time_signatures[0].num, 6);
    assert_eq!(m.time_signatures[0].den, 8);
    assert_eq!(m.track.index, 1);
    assert!(m.warnings.is_empty());
}

fn three_tracks() -> Vec<u8> {
    SmfBuilder::new(Format::Parallel, PPQ)
        .track(TrackBuilder::new().tempo_micros(0, 500_000))
        .track(TrackBuilder::new().name("Lead").note(0, 480, 60))
        .track(
            TrackBuilder::new()
                .name("Harmony")
                .note(0, 480, 60)
                .note(480, 480, 62)
                .note(960, 480, 64),
        )
        .build()
}

#[test]
fn default_track_has_the_most_notes_and_warns_about_the_others() {
    let m = analyze(&three_tracks());
    assert_eq!(m.track.index, 2);
    assert_eq!(m.track.name.as_deref(), Some("Harmony"));
    assert_eq!(codes(&m), vec![WarningCode::MultipleNoteTracks]);
    let msg = &m.warnings[0].message;
    assert!(msg.contains("Lead") && msg.contains("Harmony"));
}

#[test]
fn track_can_be_selected_by_index_or_name() {
    let by_index = AnalyzeOptions {
        track: Some(TrackSelector::Index(1)),
        ..AnalyzeOptions::default()
    };
    let m = analyze_smf(&three_tracks(), &by_index).unwrap();
    assert_eq!(m.track.name.as_deref(), Some("Lead"));
    assert!(m.warnings.is_empty());

    let by_name = AnalyzeOptions {
        track: Some(TrackSelector::Name("Lead".to_string())),
        ..AnalyzeOptions::default()
    };
    assert_eq!(
        analyze_smf(&three_tracks(), &by_name).unwrap().track.index,
        1
    );
}

#[test]
fn selecting_a_missing_track_is_an_error() {
    for sel in [TrackSelector::Index(9), TrackSelector::Name("Nope".into())] {
        let opts = AnalyzeOptions {
            track: Some(sel),
            ..AnalyzeOptions::default()
        };
        assert!(matches!(
            analyze_smf(&three_tracks(), &opts),
            Err(MelodyError::TrackNotFound(_))
        ));
    }
}

#[test]
fn selecting_a_track_without_notes_is_an_error() {
    let opts = AnalyzeOptions {
        track: Some(TrackSelector::Index(0)),
        ..AnalyzeOptions::default()
    };
    assert!(matches!(
        analyze_smf(&three_tracks(), &opts),
        Err(MelodyError::TrackHasNoNotes(0))
    ));
}

#[test]
fn smf_without_notes_is_an_error() {
    let bytes = single_track(TrackBuilder::new().tempo_micros(0, 500_000));
    assert!(matches!(
        analyze_smf(&bytes, &AnalyzeOptions::default()),
        Err(MelodyError::NoNotes)
    ));
}

#[test]
fn channel_option_selects_notes_in_a_format_0_file() {
    let track = TrackBuilder::new()
        .note_ch(0, 0, 480, 60)
        .note_ch(1, 0, 480, 72)
        .note_ch(1, 480, 480, 74);
    let bytes = single_track(track);
    let opts = AnalyzeOptions {
        channel: Some(1),
        ..AnalyzeOptions::default()
    };
    let m = analyze_smf(&bytes, &opts).unwrap();
    let pitches: Vec<u8> = m
        .phrases
        .iter()
        .flat_map(|p| p.notes.iter().map(|n| n.pitch))
        .collect();
    assert_eq!(pitches, vec![72, 74]);
}

#[test]
fn note_on_with_zero_velocity_ends_the_note() {
    let track = TrackBuilder::new()
        .note_on(0, 0, 60, 90)
        .note_on(0, 480, 60, 0);
    let m = analyze(&single_track(track));
    assert_eq!(m.phrases[0].notes[0].dur, 480);
    assert!(m.warnings.is_empty());
}

#[test]
fn unclosed_note_is_closed_at_track_end_with_a_warning() {
    let track = TrackBuilder::new().note_on(0, 0, 60, 90).end(960);
    let m = analyze(&single_track(track));
    assert_eq!(m.phrases[0].notes[0].dur, 960);
    assert_eq!(codes(&m), vec![WarningCode::UnclosedNote]);
}

#[test]
fn smpte_timing_is_rejected() {
    let bytes = SmfBuilder::new(Format::SingleTrack, PPQ)
        .track(simple_track())
        .build_timecode();
    assert!(matches!(
        analyze_smf(&bytes, &AnalyzeOptions::default()),
        Err(MelodyError::UnsupportedTiming)
    ));
}

#[test]
fn sequential_format_is_rejected() {
    let bytes = SmfBuilder::new(Format::Sequential, PPQ)
        .track(simple_track())
        .build();
    assert!(matches!(
        analyze_smf(&bytes, &AnalyzeOptions::default()),
        Err(MelodyError::UnsupportedFormat)
    ));
}

#[test]
fn broken_bytes_are_a_parse_error() {
    for bytes in [&b""[..], &[1, 2, 3][..], &b"MThd\0\0\0\x06"[..]] {
        assert!(matches!(
            analyze_smf(bytes, &AnalyzeOptions::default()),
            Err(MelodyError::Parse(_))
        ));
    }
}

#[test]
fn zero_ppq_is_rejected() {
    let bytes = SmfBuilder::new(Format::SingleTrack, 0)
        .track(simple_track())
        .build();
    assert!(matches!(
        analyze_smf(&bytes, &AnalyzeOptions::default()),
        Err(MelodyError::InvalidPpq)
    ));
}

#[test]
fn invalid_time_signature_and_tempo_are_ignored_with_warnings() {
    let track = simple_track()
        .tempo_micros(0, 0)
        .time_sig(0, 0, 2)
        .time_sig(0, 4, 7);
    let m = analyze(&single_track(track));
    assert_eq!(
        codes(&m),
        vec![
            WarningCode::InvalidTempo,
            WarningCode::InvalidTimeSignature,
            WarningCode::InvalidTimeSignature
        ]
    );
    assert_eq!(
        m.tempo,
        vec![TempoChange {
            tick: 0,
            bpm: 120.0
        }]
    );
    assert_eq!(m.time_signatures.len(), 1);
    assert_eq!(m.time_signatures[0].num, 4);
}

#[test]
fn invalid_options_are_rejected() {
    let bytes = single_track(simple_track());
    let mut cases: Vec<AnalyzeOptions> = Vec::new();
    let mut with = |f: &dyn Fn(&mut AnalyzeOptions)| {
        let mut o = AnalyzeOptions::default();
        f(&mut o);
        cases.push(o);
    };
    with(&|o| o.phrase.max_bars = 0);
    with(&|o| o.phrase.rest_quarters = 0.0);
    with(&|o| o.phrase.rest_quarters = f64::NAN);
    with(&|o| o.long_quarters = -1.0);
    with(&|o| o.beat_tolerance_quarters = f64::INFINITY);
    with(&|o| o.syncopation_max_quarters = 0.0);
    with(&|o| o.min_note_quarters = -0.1);
    with(&|o| o.capacity.min_mora_quarters = 0.0);
    with(&|o| o.channel = Some(16));
    with(&|o| {
        o.meter_patterns = vec![MeterPattern {
            num: 4,
            den: 4,
            pattern: vec![BeatStrength::Strong; 3],
        }]
    });
    for opts in cases {
        assert!(
            matches!(
                analyze_smf(&bytes, &opts),
                Err(MelodyError::InvalidOption(_))
            ),
            "{opts:?}"
        );
    }
}

#[test]
fn meter_pattern_override_changes_beat_strength() {
    let track = TrackBuilder::new().note(0, 480, 60).note(480, 480, 62);
    let opts = AnalyzeOptions {
        meter_patterns: vec![MeterPattern {
            num: 4,
            den: 4,
            pattern: vec![
                BeatStrength::Strong,
                BeatStrength::Medium,
                BeatStrength::Weak,
                BeatStrength::Weak,
            ],
        }],
        ..AnalyzeOptions::default()
    };
    let m = analyze_smf(&single_track(track), &opts).unwrap();
    assert_eq!(m.phrases[0].notes[1].beat, BeatStrength::Medium);
}

#[test]
fn options_deserialize_with_defaults_for_missing_fields() {
    let empty: AnalyzeOptions = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, AnalyzeOptions::default());

    let partial: AnalyzeOptions = serde_json::from_str(
        r#"{"track": "Vocal", "phrase": {"max_bars": 8}, "monophony": {"overlap": "by_pitch"}}"#,
    )
    .unwrap();
    assert_eq!(
        partial.track,
        Some(TrackSelector::Name("Vocal".to_string()))
    );
    assert_eq!(partial.phrase.max_bars, 8);
    assert_eq!(partial.phrase.rest_quarters, 1.0);

    let by_index: AnalyzeOptions = serde_json::from_str(r#"{"track": 2}"#).unwrap();
    assert_eq!(by_index.track, Some(TrackSelector::Index(2)));
}

#[test]
fn melody_survives_a_json_round_trip() {
    let melody = analyze(&original_melody());
    let json = serde_json::to_string(&melody).unwrap();
    let back: Melody = serde_json::from_str(&json).unwrap();
    assert_eq!(melody, back);
}

#[test]
fn public_fixtures_are_analyzed_without_error() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/public");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "mid") {
            let bytes = std::fs::read(&path).unwrap();
            analyze_smf(&bytes, &AnalyzeOptions::default())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}
