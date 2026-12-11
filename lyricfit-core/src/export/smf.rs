//! 歌詞付き SMF（標準 MIDI ファイル、フォーマット 1）。
//! 歌詞は音符の開始 tick に置く Lyric メタイベント（FF 05）で表す。

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lang::Language;

use super::notes::{
    JapaneseScript, ResolvedRoles, Role, UnsungNotes, check_snap_quarters, omitted_empty_fragments,
    omitted_surface_and_phrase, resolve_roles, snap_score, unsupported, validate,
};
use super::{
    AlignedScore, Capability, ExportError, ExportReport, ExportSink, ExportStatus, Exporter,
    ExporterInfo, ScoreWarning, Syllabic, options_schema, parse_options, warnings_with_omitted,
};

/// 音符のベロシティ。
const VELOCITY: u8 = 100;

/// 音符を伸ばす（hold）箇所の歌詞の書き方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmfHoldStyle {
    /// 伸ばす音符に「-」を書く（既定）
    #[default]
    Dash,
    /// 伸ばす音符に長音を書く（日本語は「ー」、英語は「-」）
    LongVowel,
    /// 伸ばす音符に歌詞を書かない
    None,
}

/// 歌詞の文字コード。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmfEncoding {
    /// UTF-8（既定）
    #[default]
    Utf8,
    /// Shift_JIS（ASCII の印字文字、ひらがな、カタカナ、長音だけ書ける）
    ShiftJis,
}

/// smf-lyrics 形式のオプション。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SmfLyricsOptions {
    /// 日本語の読みの書き方。省略時は hiragana
    pub japanese: JapaneseScript,
    /// 音符を伸ばす箇所の歌詞の書き方。省略時は dash
    pub hold: SmfHoldStyle,
    /// 歌詞を載せない音符の扱い。rest は音符を書かず、note は歌詞の無い音符として書く。省略時は rest
    pub unsung_notes: UnsungNotes,
    /// 歌詞とトラック名の文字コード。省略時は utf8
    pub encoding: SmfEncoding,
    /// 歌声のトラックの名前。省略時（null）はトラック名を含むテキスト系のメタイベントを一切書かない。
    /// 歌詞に混ざる実装があるため、必要なときだけ指定する
    pub track_name: Option<String>,
    /// 音符の始まりと終わりを 32 分音符と 16 分音符の 3 連の格子に吸着させる許容幅（4 分音符単位）。
    /// 0 で吸着しない。省略時は 0
    pub snap_quarters: f64,
}

pub struct SmfLyricsExporter;

impl Exporter for SmfLyricsExporter {
    fn id(&self) -> &'static str {
        "smf-lyrics"
    }

    fn info(&self) -> ExporterInfo {
        ExporterInfo {
            id: self.id().to_string(),
            display_name: "歌詞付き SMF（標準 MIDI ファイル）".to_string(),
            extensions: vec!["mid".to_string()],
            capabilities: vec![
                Capability::PerNoteLyrics,
                Capability::HoldNotation,
                Capability::TempoMap,
            ],
            options: options_schema::<SmfLyricsOptions>(),
            status: ExportStatus::Experimental,
        }
    }

    fn export(
        &self,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError> {
        let opts: SmfLyricsOptions = parse_options(opts)?;
        check_snap_quarters(opts.snap_quarters)?;
        let built = build(score, &opts)?;
        let file = sink.write_file("mid", &built.bytes)?;
        let mut omitted = omitted_surface_and_phrase(score);
        if score.notes.iter().any(|n| {
            n.lyric.as_ref().is_some_and(|l| {
                l.lang == Language::En
                    && matches!(
                        l.syllabic,
                        Some(Syllabic::Begin | Syllabic::Middle | Syllabic::End)
                    )
            })
        }) {
            omitted.push("音節の区切り（syllabic）".to_string());
        }
        omitted.extend(omitted_empty_fragments(&built.words, built.fragments));
        let omitted: Vec<&str> = omitted.iter().map(String::as_str).collect();
        let warnings: Vec<ScoreWarning> = warnings_with_omitted(score, &omitted);
        Ok(ExportReport {
            files: vec![file],
            warnings,
        })
    }
}

struct Built {
    bytes: Vec<u8>,
    words: Vec<String>,
    fragments: usize,
}

/// トラックに置く 1 件。`rank` は、同じ tick での並び順（小さいほど先）。
enum Item {
    Name(Vec<u8>),
    Tempo(u32),
    TimeSignature(u8, u8),
    NoteOff(u8),
    Lyric(Vec<u8>),
    NoteOn(u8),
}

impl Item {
    fn rank(&self) -> u8 {
        match self {
            Item::Name(_) => 0,
            Item::Tempo(_) => 1,
            Item::TimeSignature(..) => 2,
            Item::NoteOff(_) => 3,
            Item::Lyric(_) => 4,
            Item::NoteOn(_) => 5,
        }
    }
}

fn build(score: &AlignedScore, opts: &SmfLyricsOptions) -> Result<Built, ExportError> {
    validate(score)?;
    let snapped = snap_score(score, opts.snap_quarters);
    let score = &snapped;
    let end = validate(score)?;
    let Some(division) = u15::try_from(score.ppq) else {
        return unsupported(format!(
            "ppq {} は SMF の分解能の上限 {} を超えています",
            score.ppq,
            u15::max_value()
        ));
    };

    let ResolvedRoles {
        roles,
        rest_flags,
        words,
        fragments,
    } = resolve_roles(score, opts.japanese, opts.unsung_notes == UnsungNotes::Rest);

    let mut vocal: Vec<(u64, Item)> = Vec::new();
    if let Some(name) = &opts.track_name {
        vocal.push((0, Item::Name(encode(name, opts.encoding)?)));
    }
    for (i, n) in score.notes.iter().enumerate() {
        let (Some(role), Some(&rest)) = (roles.get(i), rest_flags.get(i)) else {
            return unsupported("歌詞の割り当てが音符の数と合いません");
        };
        if rest {
            continue;
        }
        let lyric = match role {
            Role::Silent => None,
            Role::Text(t) => Some(t.text.as_str()),
            Role::Hold(lang) => match opts.hold {
                SmfHoldStyle::None => None,
                SmfHoldStyle::Dash => Some("-"),
                SmfHoldStyle::LongVowel if *lang == Language::Ja => Some("ー"),
                SmfHoldStyle::LongVowel => Some("-"),
            },
        };
        let off = n
            .tick
            .checked_add(n.dur)
            .ok_or_else(|| ExportError::Unsupported("音符の終わりが大きすぎます".to_string()))?;
        if let Some(text) = lyric {
            vocal.push((n.tick, Item::Lyric(encode(text, opts.encoding)?)));
        }
        vocal.push((n.tick, Item::NoteOn(n.pitch)));
        vocal.push((off, Item::NoteOff(n.pitch)));
    }

    let mut conductor: Vec<(u64, Item)> = Vec::new();
    for t in score.tempo.iter().filter(|t| t.tick <= end) {
        let us = (60_000_000.0 / t.bpm).round();
        if !(1.0..=16_777_215.0).contains(&us) {
            return unsupported(format!(
                "テンポ {} bpm は SMF で表せる範囲（4 分音符あたり 1〜16777215 マイクロ秒）を超えています",
                t.bpm
            ));
        }
        // 範囲を確かめたので、切り捨てで値は変わらない
        conductor.push((t.tick, Item::Tempo(us as u32)));
    }
    for ts in score.time_signatures.iter().filter(|t| t.tick <= end) {
        if ts.num == 0 || !ts.den.is_power_of_two() {
            return unsupported(format!(
                "拍子 {}/{} は SMF で表せません（分子は 1 以上、分母は 2 の累乗が必要です）",
                ts.num, ts.den
            ));
        }
        let pow = u8::try_from(ts.den.trailing_zeros()).map_err(|_| {
            ExportError::Unsupported(format!("拍子の分母 {} が大きすぎます", ts.den))
        })?;
        conductor.push((ts.tick, Item::TimeSignature(ts.num, pow)));
    }

    conductor.sort_by_key(|(tick, item)| (*tick, item.rank()));
    vocal.sort_by_key(|(tick, item)| (*tick, item.rank()));
    let conductor_end = conductor.last().map_or(0, |(t, _)| *t);
    let smf = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(division)),
        tracks: vec![to_track(&conductor, conductor_end)?, to_track(&vocal, end)?],
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes)
        .map_err(|e| ExportError::Io(e.to_string()))?;
    Ok(Built {
        bytes,
        words,
        fragments,
    })
}

fn delta(from: u64, to: u64) -> Result<u28, ExportError> {
    to.checked_sub(from)
        .and_then(|d| u32::try_from(d).ok())
        .and_then(u28::try_from)
        .ok_or_else(|| {
            ExportError::Unsupported(format!(
                "tick の間隔が SMF の差分時間の上限 {} を超えています",
                u28::max_value()
            ))
        })
}

fn key(pitch: u8) -> Result<u7, ExportError> {
    u7::try_from(pitch)
        .ok_or_else(|| ExportError::Unsupported(format!("音高 {pitch} が MIDI の範囲外です")))
}

/// 整列済みの `items` を差分時間の列にして、`end_tick` の EndOfTrack で閉じる。
fn to_track(items: &[(u64, Item)], end_tick: u64) -> Result<Vec<TrackEvent<'_>>, ExportError> {
    let mut events = Vec::with_capacity(items.len() + 1);
    let mut cursor = 0u64;
    for (tick, item) in items {
        let delta = delta(cursor, *tick)?;
        cursor = *tick;
        let kind = match item {
            Item::Name(bytes) => TrackEventKind::Meta(MetaMessage::TrackName(bytes)),
            Item::Lyric(bytes) => TrackEventKind::Meta(MetaMessage::Lyric(bytes)),
            Item::Tempo(us) => TrackEventKind::Meta(MetaMessage::Tempo(u24::new(*us))),
            Item::TimeSignature(num, pow) => {
                TrackEventKind::Meta(MetaMessage::TimeSignature(*num, *pow, 24, 8))
            }
            Item::NoteOn(pitch) => TrackEventKind::Midi {
                channel: u4::new(0),
                message: MidiMessage::NoteOn {
                    key: key(*pitch)?,
                    vel: u7::new(VELOCITY),
                },
            },
            Item::NoteOff(pitch) => TrackEventKind::Midi {
                channel: u4::new(0),
                message: MidiMessage::NoteOff {
                    key: key(*pitch)?,
                    vel: u7::new(0),
                },
            },
        };
        events.push(TrackEvent { delta, kind });
    }
    events.push(TrackEvent {
        delta: delta(cursor, end_tick.max(cursor))?,
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    Ok(events)
}

fn encode(text: &str, encoding: SmfEncoding) -> Result<Vec<u8>, ExportError> {
    match encoding {
        SmfEncoding::Utf8 => Ok(text.as_bytes().to_vec()),
        SmfEncoding::ShiftJis => encode_shift_jis(text),
    }
}

/// Shift_JIS（CP932）のうち、歌詞に使う文字だけを書く。変換表を持たない文字は、
/// 別の文字に置き換えると歌詞が黙って変わるため、エラーにする。
fn encode_shift_jis(text: &str) -> Result<Vec<u8>, ExportError> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for c in text.chars() {
        let code = c as u32;
        let double = match code {
            0x20..=0x7E => {
                out.push(code as u8);
                continue;
            }
            0x3041..=0x3093 => 0x829F + (code - 0x3041),
            0x30A1..=0x30DF => 0x8340 + (code - 0x30A1),
            0x30E0..=0x30F6 => 0x8380 + (code - 0x30E0),
            0x30FC => 0x815B,
            _ => {
                return unsupported(format!(
                    "文字「{c}」（U+{code:04X}）は Shift_JIS で書き出せません。encoding を utf8 にしてください"
                ));
            }
        };
        out.push((double >> 8) as u8);
        out.push((double & 0xFF) as u8);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::align::SegmentKind;
    use crate::export::MemorySink;
    use crate::export::testutil::sample_score;
    use crate::export::{AlignedNote, NoteLyric, ScoreWarningCode};
    use crate::melody::{AnalyzeOptions, TempoChange, TimeSignatureChange, analyze_smf};
    use serde_json::json;

    pub(crate) fn export_bytes(score: &AlignedScore, opts: &Value) -> Result<Vec<u8>, ExportError> {
        let mut sink = MemorySink::default();
        SmfLyricsExporter.export(score, opts, &mut sink)?;
        assert_eq!(sink.files.len(), 1);
        assert_eq!(sink.files[0].0, "mid");
        Ok(sink.files.remove(0).1)
    }

    fn text_of(bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(s) => format!("{s:?}"),
            Err(_) => bytes.iter().fold(String::from("0x"), |mut s, b| {
                let _ = write!(s, "{b:02X}");
                s
            }),
        }
    }

    /// 全トラックのイベントを（tick、トラック、内容）の行にする。
    pub(crate) fn dump(bytes: &[u8]) -> String {
        let smf = Smf::parse(bytes).expect("SMF を読めること");
        let mut out = String::new();
        let Timing::Metrical(ppq) = smf.header.timing else {
            panic!("Metrical のはず");
        };
        writeln!(out, "format={:?} ppq={ppq}", smf.header.format).expect("書けること");
        for (t, track) in smf.tracks.iter().enumerate() {
            let mut tick = 0u64;
            for ev in track {
                tick += u64::from(ev.delta.as_int());
                let desc = match &ev.kind {
                    TrackEventKind::Midi { channel, message } => match message {
                        MidiMessage::NoteOn { key, vel } => {
                            format!("NoteOn ch{channel} key{key} vel{vel}")
                        }
                        MidiMessage::NoteOff { key, vel } => {
                            format!("NoteOff ch{channel} key{key} vel{vel}")
                        }
                        other => format!("{other:?}"),
                    },
                    TrackEventKind::Meta(MetaMessage::Lyric(b)) => {
                        format!("Lyric {}", text_of(b))
                    }
                    TrackEventKind::Meta(MetaMessage::TrackName(b)) => {
                        format!("TrackName {}", text_of(b))
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(us)) => format!("Tempo {us}"),
                    TrackEventKind::Meta(MetaMessage::TimeSignature(n, d, c, b)) => {
                        format!("TimeSignature {n}/{} clocks{c} 32nds{b}", 1u32 << d)
                    }
                    TrackEventKind::Meta(MetaMessage::EndOfTrack) => "EndOfTrack".to_string(),
                    other => format!("{other:?}"),
                };
                writeln!(out, "{tick:>6} t{t} {desc}").expect("書けること");
            }
        }
        out
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Ev {
        Lyric(Vec<u8>),
        Name(Vec<u8>),
        NoteOn,
        NoteOff,
        OtherMeta(String),
    }

    fn events(bytes: &[u8]) -> Vec<(usize, u64, Ev)> {
        let smf = Smf::parse(bytes).expect("SMF を読めること");
        let mut out = Vec::new();
        for (t, track) in smf.tracks.iter().enumerate() {
            let mut tick = 0u64;
            for ev in track {
                tick += u64::from(ev.delta.as_int());
                let e = match &ev.kind {
                    TrackEventKind::Meta(MetaMessage::Lyric(b)) => Ev::Lyric(b.to_vec()),
                    TrackEventKind::Meta(MetaMessage::TrackName(b)) => Ev::Name(b.to_vec()),
                    TrackEventKind::Meta(MetaMessage::Tempo(_)) => Ev::OtherMeta("tempo".into()),
                    TrackEventKind::Meta(MetaMessage::TimeSignature(..)) => {
                        Ev::OtherMeta("time_signature".into())
                    }
                    TrackEventKind::Meta(MetaMessage::EndOfTrack) => {
                        Ev::OtherMeta("end_of_track".into())
                    }
                    TrackEventKind::Meta(m) => Ev::OtherMeta(format!("{m:?}")),
                    TrackEventKind::Midi {
                        message: MidiMessage::NoteOn { .. },
                        ..
                    } => Ev::NoteOn,
                    TrackEventKind::Midi {
                        message: MidiMessage::NoteOff { .. },
                        ..
                    } => Ev::NoteOff,
                    other => Ev::OtherMeta(format!("{other:?}")),
                };
                out.push((t, tick, e));
            }
        }
        out
    }

    fn lyrics(bytes: &[u8]) -> Vec<(u64, Vec<u8>)> {
        events(bytes)
            .into_iter()
            .filter_map(|(_, tick, e)| match e {
                Ev::Lyric(b) => Some((tick, b)),
                _ => None,
            })
            .collect()
    }

    fn lyric_strings(bytes: &[u8]) -> Vec<String> {
        lyrics(bytes)
            .into_iter()
            .map(|(_, b)| String::from_utf8(b).expect("UTF-8 のはず"))
            .collect()
    }

    fn note_count(bytes: &[u8]) -> usize {
        events(bytes)
            .iter()
            .filter(|(_, _, e)| *e == Ev::NoteOn)
            .count()
    }

    #[test]
    fn output_matches_snapshot() {
        let bytes = export_bytes(&sample_score(), &Value::Null).expect("書き出せること");
        insta::assert_snapshot!(dump(&bytes));
    }

    #[test]
    fn round_trips_notes_tempo_and_meter() {
        let mut score = sample_score();
        score.tempo.push(TempoChange {
            tick: 1920,
            bpm: 90.0,
        });
        score.time_signatures.push(TimeSignatureChange {
            tick: 1920,
            num: 3,
            den: 8,
        });
        let bytes = export_bytes(&score, &Value::Null).expect("書き出せること");
        let melody = analyze_smf(&bytes, &AnalyzeOptions::default()).expect("読めること");
        assert_eq!(melody.ppq, score.ppq);
        assert_eq!(melody.tempo.len(), score.tempo.len());
        for (read, want) in melody.tempo.iter().zip(&score.tempo) {
            // テンポは整数マイクロ秒に丸めるので、bpm は厳密には戻らない
            assert_eq!(read.tick, want.tick);
            assert!((read.bpm - want.bpm).abs() < 1e-3, "{read:?} {want:?}");
        }
        assert_eq!(melody.time_signatures, score.time_signatures);
        let read: Vec<(u64, u64, u8)> = melody
            .phrases
            .iter()
            .flat_map(|p| p.notes.iter().map(|n| (n.tick, n.dur, n.pitch)))
            .collect();
        // sample_score の rest は既定（unsung_notes = rest）で書かない
        let expected: Vec<(u64, u64, u8)> = score
            .notes
            .iter()
            .filter(|n| n.lyric.as_ref().is_none_or(|l| l.kind != SegmentKind::Rest))
            .map(|n| (n.tick, n.dur, n.pitch))
            .collect();
        assert_eq!(read, expected);
    }

    #[test]
    fn default_output_has_no_text_events_besides_lyrics() {
        let bytes = export_bytes(&sample_score(), &Value::Null).expect("書き出せること");
        for (_, _, e) in events(&bytes) {
            assert!(!matches!(e, Ev::Name(_)), "{e:?}");
            if let Ev::OtherMeta(m) = e {
                assert!(
                    ["tempo", "time_signature", "end_of_track"].contains(&m.as_str()),
                    "{m}"
                );
            }
        }
    }

    #[test]
    fn track_name_is_written_once_in_the_vocal_track() {
        let bytes =
            export_bytes(&sample_score(), &json!({"track_name": "Vocal"})).expect("書き出せること");
        let all = events(&bytes);
        let names: Vec<_> = all
            .iter()
            .filter_map(|(t, tick, e)| match e {
                Ev::Name(b) => Some((*t, *tick, b.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec![(1, 0, b"Vocal".to_vec())]);
        let first = all.iter().find(|(t, _, _)| *t == 1);
        assert!(matches!(first, Some((_, 0, Ev::Name(_)))));
    }

    #[test]
    fn events_at_a_shared_tick_are_off_then_lyric_then_on() {
        let bytes = export_bytes(&sample_score(), &Value::Null).expect("書き出せること");
        let vocal: Vec<_> = events(&bytes)
            .into_iter()
            .filter(|(t, tick, _)| *t == 1 && *tick == 480)
            .map(|(_, _, e)| e)
            .collect();
        assert_eq!(vocal.len(), 3);
        assert_eq!(vocal[0], Ev::NoteOff);
        assert!(matches!(vocal[1], Ev::Lyric(_)));
        assert_eq!(vocal[2], Ev::NoteOn);
    }

    #[test]
    fn notes_use_channel_one_velocity_100_and_zero_velocity_note_off() {
        let dumped = dump(&export_bytes(&sample_score(), &Value::Null).expect("書き出せること"));
        assert!(dumped.contains("NoteOn ch0 key60 vel100"), "{dumped}");
        assert!(dumped.contains("NoteOff ch0 key60 vel0"), "{dumped}");
    }

    #[test]
    fn hold_styles() {
        let score = sample_score();
        let lyrics_for = |opts: Value| lyric_strings(&export_bytes(&score, &opts).expect("ok"));
        assert_eq!(lyrics_for(Value::Null), ["そ", "ら", "-", "あ", "い"]);
        assert_eq!(
            lyrics_for(json!({"hold": "long_vowel"})),
            ["そ", "ら", "ー", "あ", "い"]
        );
        assert_eq!(
            lyrics_for(json!({"hold": "none"})),
            ["そ", "ら", "あ", "い"]
        );
    }

    #[test]
    fn long_vowel_hold_follows_the_language_of_the_sung_word() {
        let mut score = sample_score();
        for n in &mut score.notes {
            if let Some(l) = &mut n.lyric {
                l.lang = Language::En;
            }
        }
        let bytes = export_bytes(&score, &json!({"hold": "long_vowel"})).expect("ok");
        assert_eq!(lyric_strings(&bytes)[2], "-");
    }

    #[test]
    fn unsung_notes_rest_drops_and_note_keeps_the_note_without_lyric() {
        let score = sample_score();
        let rest = export_bytes(&score, &json!({"unsung_notes": "rest"})).expect("ok");
        let note = export_bytes(&score, &json!({"unsung_notes": "note"})).expect("ok");
        // lyric: null の音符は、どちらでも歌詞なしで残る
        assert_eq!(note_count(&rest), 6);
        assert_eq!(note_count(&note), 7);
        assert_eq!(lyrics(&rest).len(), lyrics(&note).len());
        assert!(
            !lyrics(&note)
                .iter()
                .any(|(tick, _)| *tick == 1440 || *tick == 2880),
            "歌詞なしの音符に歌詞が付いた"
        );
    }

    #[test]
    fn split_notes_each_carry_their_own_lyric() {
        let bytes = export_bytes(&sample_score(), &Value::Null).expect("ok");
        let at: Vec<_> = lyrics(&bytes)
            .into_iter()
            .map(|(tick, b)| (tick, String::from_utf8(b).expect("utf8")))
            .collect();
        assert!(at.contains(&(1920, "あ".to_string())));
        assert!(at.contains(&(2400, "い".to_string())));
    }

    #[test]
    fn japanese_scripts() {
        let mut score = sample_score();
        for (n, kana) in score.notes.iter_mut().zip(["ソ", "ラ", "", "", "ア", "イ"]) {
            if let Some(l) = n.lyric.as_mut().filter(|l| !l.reading.is_empty()) {
                l.reading = kana.to_string();
            }
        }
        let lyrics_for = |opts: Value| lyric_strings(&export_bytes(&score, &opts).expect("ok"));
        assert_eq!(lyrics_for(Value::Null), ["そ", "ら", "-", "あ", "い"]);
        assert_eq!(
            lyrics_for(json!({"japanese": "katakana"})),
            ["ソ", "ラ", "-", "ア", "イ"]
        );
        let romaji = export_bytes(&score, &json!({"japanese": "romaji"})).expect("ok");
        assert_eq!(lyric_strings(&romaji), ["so", "ra", "-", "a", "i"]);
        for (_, b) in lyrics(&romaji) {
            assert!(b.is_ascii(), "{b:?}");
        }
    }

    #[test]
    fn shift_jis_encodes_kana_and_long_vowel() {
        let bytes = export_bytes(
            &sample_score(),
            &json!({"encoding": "shift_jis", "hold": "long_vowel", "track_name": "ボーカル"}),
        )
        .expect("ok");
        let dumped = dump(&bytes);
        assert!(dumped.contains("Lyric 0x82BB"), "{dumped}"); // そ
        assert!(dumped.contains("Lyric 0x815B"), "{dumped}"); // ー
        assert!(dumped.contains("TrackName 0x837B815B834A838B"), "{dumped}");
    }

    #[test]
    fn utf8_is_the_default_encoding() {
        let a = export_bytes(&sample_score(), &Value::Null).expect("ok");
        let b = export_bytes(&sample_score(), &json!({"encoding": "utf8"})).expect("ok");
        assert_eq!(a, b);
        assert!(lyrics(&a).iter().any(|(_, l)| l == "そ".as_bytes()));
    }

    #[test]
    fn unsupported_shift_jis_character_is_an_error() {
        for bad in ["ゔ", "漢", "é", "\u{7f}", "ヷ"] {
            let mut score = sample_score();
            if let Some(l) = &mut score.notes[0].lyric {
                l.reading = bad.to_string();
            }
            let err = export_bytes(&score, &json!({"encoding": "shift_jis"})).unwrap_err();
            assert!(
                matches!(err, ExportError::Unsupported(ref m) if m.contains(bad)),
                "{err}"
            );
        }
        let err = export_bytes(
            &sample_score(),
            &json!({"encoding": "shift_jis", "track_name": "歌"}),
        )
        .unwrap_err();
        assert!(matches!(err, ExportError::Unsupported(_)));
    }

    /// CP932 の変換結果（Python の `chr(cp).encode("cp932")` で確かめた値）。
    #[test]
    fn shift_jis_mapping_boundaries() {
        let enc = |s: &str| encode_shift_jis(s).expect("変換できること");
        assert_eq!(enc(" ~"), [0x20, 0x7E]);
        assert_eq!(enc("ぁ"), [0x82, 0x9F]);
        assert_eq!(enc("あ"), [0x82, 0xA0]);
        assert_eq!(enc("ん"), [0x82, 0xF1]);
        assert_eq!(enc("ァ"), [0x83, 0x40]);
        assert_eq!(enc("ミ"), [0x83, 0x7E]);
        assert_eq!(enc("ム"), [0x83, 0x80]);
        assert_eq!(enc("ヴ"), [0x83, 0x94]);
        assert_eq!(enc("ヶ"), [0x83, 0x96]);
        assert_eq!(enc("ー"), [0x81, 0x5B]);
        for bad in ["ゔ", "ゕ", "゠", "ヷ", "・", "\t", "\u{7f}"] {
            assert!(encode_shift_jis(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn shift_jis_hiragana_and_katakana_match_cp932_table() {
        // 全文字の CP932 コード（Python の cp932 エンコーダで生成）
        let hira: Vec<u16> = (0x829F..=0x82F1).collect();
        let kata: Vec<u16> = (0x8340..=0x837E).chain(0x8380..=0x8396).collect();
        let hira_chars: String = ('ぁ'..='ん').collect();
        let kata_chars: String = ('ァ'..='ヶ').collect();
        let pairs = |s: &str| -> Vec<u16> {
            encode_shift_jis(s)
                .expect("ok")
                .chunks(2)
                .map(|c| (u16::from(c[0]) << 8) | u16::from(c[1]))
                .collect()
        };
        assert_eq!(pairs(&hira_chars), hira);
        assert_eq!(pairs(&kata_chars), kata);
    }

    #[test]
    fn errors_for_unrepresentable_scores() {
        let ok = sample_score();
        let mut s = ok.clone();
        s.ppq = 0;
        assert!(matches!(
            export_bytes(&s, &Value::Null),
            Err(ExportError::Unsupported(_))
        ));
        let mut s = ok.clone();
        s.ppq = 0x8000;
        assert!(matches!(
            export_bytes(&s, &Value::Null),
            Err(ExportError::Unsupported(_))
        ));
        let mut s = ok.clone();
        s.ppq = 0x7FFF;
        assert!(export_bytes(&s, &Value::Null).is_ok());
        for bpm in [0.0001, 1e9, f64::NAN] {
            let mut s = ok.clone();
            s.tempo[0].bpm = bpm;
            assert!(
                matches!(
                    export_bytes(&s, &Value::Null),
                    Err(ExportError::Unsupported(_))
                ),
                "{bpm}"
            );
        }
        for (num, den) in [(4, 3), (0, 4)] {
            let mut s = ok.clone();
            s.time_signatures[0].num = num;
            s.time_signatures[0].den = den;
            assert!(
                matches!(
                    export_bytes(&s, &Value::Null),
                    Err(ExportError::Unsupported(_))
                ),
                "{num}/{den}"
            );
        }
        let mut s = ok.clone();
        s.notes[0].tick = 0x1000_0000 + 1;
        s.notes.truncate(1);
        assert!(matches!(
            export_bytes(&s, &Value::Null),
            Err(ExportError::Unsupported(_))
        ));
    }

    #[test]
    fn invalid_options_are_rejected() {
        for opts in [
            json!({"snap_quarters": -1.0}),
            json!({"snap_quarters": f64::INFINITY.to_string()}),
            json!({"bogus": 1}),
            json!({"hold": "extend"}),
            json!({"encoding": "euc"}),
        ] {
            assert!(
                matches!(
                    export_bytes(&sample_score(), &opts),
                    Err(ExportError::InvalidOptions(_))
                ),
                "{opts}"
            );
        }
    }

    #[test]
    fn snap_quarters_moves_note_boundaries() {
        let mut score = sample_score();
        score.notes[1].tick += 2;
        score.notes[0].dur += 2;
        score.notes[1].dur -= 2;
        let raw = export_bytes(&score, &Value::Null).expect("ok");
        assert!(dump(&raw).contains("   482 t1 NoteOn"), "{}", dump(&raw));
        let snapped = export_bytes(&score, &json!({"snap_quarters": 0.0625})).expect("ok");
        assert!(
            dump(&snapped).contains("   480 t1 NoteOn"),
            "{}",
            dump(&snapped)
        );
    }

    #[test]
    fn tempo_is_not_invented_when_the_score_has_none() {
        let mut score = sample_score();
        score.tempo.clear();
        score.time_signatures.clear();
        let dumped = dump(&export_bytes(&score, &Value::Null).expect("ok"));
        assert!(
            !dumped.contains("Tempo") && !dumped.contains("TimeSignature"),
            "{dumped}"
        );
    }

    fn en_note(tick: u64, reading: &str, syllabic: Option<Syllabic>) -> AlignedNote {
        AlignedNote {
            phrase: 0,
            idx: (tick / 480) as u32,
            bar: 1,
            tick,
            dur: 480,
            pitch: 62,
            lyric: Some(NoteLyric {
                surface: "twinkle".to_string(),
                reading: reading.to_string(),
                kind: SegmentKind::Normal,
                syllabic,
                lang: Language::En,
            }),
        }
    }

    fn omitted_message(score: &AlignedScore) -> Option<String> {
        let mut sink = MemorySink::default();
        let report = SmfLyricsExporter
            .export(score, &Value::Null, &mut sink)
            .expect("ok");
        report
            .warnings
            .into_iter()
            .find(|w| w.code == ScoreWarningCode::FormatOmitsInfo)
            .map(|w| w.message)
    }

    #[test]
    fn omitted_info_follows_the_input() {
        let mut score = sample_score();
        score.notes = vec![
            en_note(0, "twin", Some(Syllabic::Begin)),
            en_note(480, "kle", Some(Syllabic::End)),
        ];
        let msg = omitted_message(&score).expect("警告があること");
        assert!(
            msg.contains("表記") && msg.contains("フレーズ番号"),
            "{msg}"
        );
        assert!(msg.contains("音節の区切り（syllabic）"), "{msg}");

        score.notes = vec![en_note(0, "twin", Some(Syllabic::Single))];
        let msg = omitted_message(&score).expect("警告があること");
        assert!(!msg.contains("音節の区切り"), "{msg}");

        let mut empty = score.clone();
        empty.notes.push(en_note(480, "", Some(Syllabic::End)));
        let msg = omitted_message(&empty).expect("警告があること");
        assert!(msg.contains("綴りが空の音節（twinkle）"), "{msg}");
    }

    #[test]
    fn empty_fragment_follows_the_hold_option() {
        let mut score = sample_score();
        score.notes = vec![
            en_note(0, "twin", Some(Syllabic::Begin)),
            en_note(480, "", Some(Syllabic::End)),
        ];
        let dash = export_bytes(&score, &Value::Null).expect("ok");
        assert_eq!(lyric_strings(&dash), ["twin", "-"]);
        let none = export_bytes(&score, &json!({"hold": "none"})).expect("ok");
        assert_eq!(lyric_strings(&none), ["twin"]);
        assert_eq!(note_count(&none), 2);
    }

    #[test]
    fn info_describes_the_format() {
        let info = SmfLyricsExporter.info();
        assert_eq!(info.id, "smf-lyrics");
        assert_eq!(info.extensions, ["mid"]);
        assert_eq!(info.status, ExportStatus::Experimental);
        assert!(!info.capabilities.contains(&Capability::Syllabic));
        assert!(info.options["properties"]["encoding"].is_object());
    }
}
