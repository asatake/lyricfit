//! SMF の読み込み。トラックの選択、音符の組み立て、テンポと拍子の収集を行う。

use std::collections::{HashMap, VecDeque};

use midly::{Format, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

use super::{
    AnalyzeOptions, MelodyError, MelodyWarning, TempoChange, TimeSignatureChange, TrackInfo,
    TrackSelector, WarningCode,
};

/// 組み立てた直後の音符（単旋律化の前）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawNote {
    pub tick: u64,
    pub dur: u64,
    pub pitch: u8,
}

/// 解析対象として選んだトラックと、曲全体のテンポ・拍子。
#[derive(Debug)]
pub(crate) struct SmfData {
    pub ppq: u16,
    pub tempo: Vec<TempoChange>,
    pub time_signatures: Vec<TimeSignatureChange>,
    pub track: TrackInfo,
    /// 開始 tick、音高の順に並べた音符
    pub notes: Vec<RawNote>,
    pub warnings: Vec<MelodyWarning>,
}

const DEFAULT_BPM: f64 = 120.0;

#[derive(Debug, Default)]
struct TrackScan {
    name: Option<String>,
    notes: Vec<RawNote>,
    unclosed: u64,
    first_unclosed_tick: Option<u64>,
}

#[derive(Debug, Default)]
struct GlobalEvents {
    tempo: Vec<TempoChange>,
    time_signatures: Vec<TimeSignatureChange>,
    warnings: Vec<MelodyWarning>,
}

fn scan_track(
    track: &[TrackEvent<'_>],
    channel_filter: Option<u8>,
    global: &mut GlobalEvents,
) -> Result<TrackScan, MelodyError> {
    let mut scan = TrackScan::default();
    let mut open: HashMap<(u8, u8), VecDeque<usize>> = HashMap::new();
    let mut tick: u64 = 0;

    for ev in track {
        tick = tick
            .checked_add(u64::from(ev.delta.as_int()))
            .ok_or_else(|| MelodyError::Parse("tick の合計が上限を超えました".to_string()))?;
        match &ev.kind {
            TrackEventKind::Midi { channel, message } => {
                let ch = channel.as_int();
                if channel_filter.is_some_and(|f| f != ch) {
                    continue;
                }
                match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                        open.entry((ch, key.as_int()))
                            .or_default()
                            .push_back(scan.notes.len());
                        scan.notes.push(RawNote {
                            tick,
                            dur: 0,
                            pitch: key.as_int(),
                        });
                    }
                    MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                        // 先に鳴らした音から閉じる（FIFO）
                        if let Some(i) = open
                            .get_mut(&(ch, key.as_int()))
                            .and_then(VecDeque::pop_front)
                            && let Some(n) = scan.notes.get_mut(i)
                        {
                            n.dur = tick.saturating_sub(n.tick);
                        }
                    }
                    _ => {}
                }
            }
            TrackEventKind::Meta(MetaMessage::TrackName(bytes)) => {
                if scan.name.is_none() {
                    scan.name = Some(String::from_utf8_lossy(bytes).into_owned());
                }
            }
            TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                let us = us.as_int();
                if us == 0 {
                    global.warnings.push(MelodyWarning {
                        code: WarningCode::InvalidTempo,
                        message: "テンポが 0 のイベントを無視しました".to_string(),
                        tick: Some(tick),
                    });
                } else {
                    global.tempo.push(TempoChange {
                        tick,
                        bpm: 60_000_000.0 / f64::from(us),
                    });
                }
            }
            TrackEventKind::Meta(MetaMessage::TimeSignature(num, den_pow2, _, _)) => {
                if *num == 0 || *den_pow2 >= 7 {
                    global.warnings.push(MelodyWarning {
                        code: WarningCode::InvalidTimeSignature,
                        message: format!(
                            "拍子 {num}/2^{den_pow2} のイベントを無視しました（分子は 1 以上、分母は 64 以下が必要です）"
                        ),
                        tick: Some(tick),
                    });
                } else {
                    global.time_signatures.push(TimeSignatureChange {
                        tick,
                        num: *num,
                        den: 1u16 << den_pow2,
                    });
                }
            }
            _ => {}
        }
    }

    // 閉じない音符はトラック末尾で閉じる
    for &i in open.values().flatten() {
        if let Some(n) = scan.notes.get_mut(i) {
            n.dur = tick.saturating_sub(n.tick);
            scan.unclosed += 1;
            scan.first_unclosed_tick =
                Some(scan.first_unclosed_tick.map_or(n.tick, |t| t.min(n.tick)));
        }
    }
    Ok(scan)
}

/// tick 順に並べ、同じ tick は後のものを残す。tick 0 に無ければ既定値を補う。
fn normalize<T>(mut items: Vec<T>, tick_of: impl Fn(&T) -> u64, default: T) -> Vec<T> {
    items.sort_by_key(&tick_of);
    let mut out: Vec<T> = Vec::with_capacity(items.len() + 1);
    for item in items {
        if out.last().is_some_and(|l| tick_of(l) == tick_of(&item)) {
            out.pop();
        }
        out.push(item);
    }
    if out.first().is_none_or(|f| tick_of(f) > 0) {
        out.insert(0, default);
    }
    out
}

fn describe(index: usize, scan: &TrackScan) -> String {
    match &scan.name {
        Some(name) => format!("#{index} \"{name}\"（{} 音）", scan.notes.len()),
        None => format!("#{index}（{} 音）", scan.notes.len()),
    }
}

pub(crate) fn read_smf(data: &[u8], opts: &AnalyzeOptions) -> Result<SmfData, MelodyError> {
    let smf = Smf::parse(data).map_err(|e| MelodyError::Parse(e.to_string()))?;
    let ppq = match smf.header.timing {
        Timing::Metrical(p) => p.as_int(),
        Timing::Timecode(..) => return Err(MelodyError::UnsupportedTiming),
    };
    if ppq == 0 {
        return Err(MelodyError::InvalidPpq);
    }
    if matches!(smf.header.format, Format::Sequential) {
        return Err(MelodyError::UnsupportedFormat);
    }

    let mut global = GlobalEvents::default();
    let mut scans = Vec::with_capacity(smf.tracks.len());
    for track in &smf.tracks {
        scans.push(scan_track(track, opts.channel, &mut global)?);
    }

    let mut warnings = std::mem::take(&mut global.warnings);
    let with_notes: Vec<usize> = scans
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.notes.is_empty())
        .map(|(i, _)| i)
        .collect();

    let selected = match &opts.track {
        Some(sel) => {
            let found = match sel {
                TrackSelector::Index(i) => scans.get(*i).map(|_| *i),
                TrackSelector::Name(n) => scans
                    .iter()
                    .position(|s| s.name.as_deref() == Some(n.as_str())),
            };
            let Some(i) = found else {
                let what = match sel {
                    TrackSelector::Index(i) => format!("番号 {i}"),
                    TrackSelector::Name(n) => format!("名前 \"{n}\""),
                };
                return Err(MelodyError::TrackNotFound(what));
            };
            if !with_notes.contains(&i) {
                return Err(MelodyError::TrackHasNoNotes(i));
            }
            i
        }
        None => {
            // 最多の音符数、同数なら番号が小さい方
            let mut best: Option<(usize, usize)> = None;
            for &i in &with_notes {
                let n = scans.get(i).map_or(0, |s| s.notes.len());
                if best.is_none_or(|(_, bn)| n > bn) {
                    best = Some((i, n));
                }
            }
            let Some((i, _)) = best else {
                return Err(MelodyError::NoNotes);
            };
            if with_notes.len() > 1 {
                let list: Vec<String> = with_notes
                    .iter()
                    .filter_map(|&j| scans.get(j).map(|s| describe(j, s)))
                    .collect();
                warnings.push(MelodyWarning {
                    code: WarningCode::MultipleNoteTracks,
                    message: format!(
                        "音符を持つトラックが複数あります（{}）。音符数が最多のトラック #{i} を使います。`track` で指定できます",
                        list.join("、")
                    ),
                    tick: None,
                });
            }
            i
        }
    };

    let scan = scans.swap_remove(selected);
    if scan.unclosed > 0 {
        warnings.push(MelodyWarning {
            code: WarningCode::UnclosedNote,
            message: format!(
                "NoteOff が無い音符が {} 個あったため、トラック末尾で閉じました",
                scan.unclosed
            ),
            tick: scan.first_unclosed_tick,
        });
    }

    let mut notes = scan.notes;
    notes.sort_by_key(|n| (n.tick, n.pitch));

    Ok(SmfData {
        ppq,
        tempo: normalize(
            global.tempo,
            |t| t.tick,
            TempoChange {
                tick: 0,
                bpm: DEFAULT_BPM,
            },
        ),
        time_signatures: normalize(
            global.time_signatures,
            |t| t.tick,
            TimeSignatureChange {
                tick: 0,
                num: 4,
                den: 4,
            },
        ),
        track: TrackInfo {
            index: selected,
            name: scan.name,
        },
        notes,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use midly::num::{u4, u7, u15, u24, u28};
    use midly::{Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

    use super::*;

    fn ev(delta: u32, kind: TrackEventKind<'static>) -> TrackEvent<'static> {
        TrackEvent {
            delta: u28::from(delta),
            kind,
        }
    }

    fn on(delta: u32, ch: u8, key: u8, vel: u8) -> TrackEvent<'static> {
        ev(
            delta,
            TrackEventKind::Midi {
                channel: u4::from(ch),
                message: MidiMessage::NoteOn {
                    key: u7::from(key),
                    vel: u7::from(vel),
                },
            },
        )
    }

    fn off(delta: u32, ch: u8, key: u8) -> TrackEvent<'static> {
        ev(
            delta,
            TrackEventKind::Midi {
                channel: u4::from(ch),
                message: MidiMessage::NoteOff {
                    key: u7::from(key),
                    vel: u7::from(0),
                },
            },
        )
    }

    fn meta(delta: u32, m: MetaMessage<'static>) -> TrackEvent<'static> {
        ev(delta, TrackEventKind::Meta(m))
    }

    fn build(format: midly::Format, ppq: u16, tracks: Vec<Vec<TrackEvent<'static>>>) -> Vec<u8> {
        let mut smf = Smf::new(Header::new(format, Timing::Metrical(u15::from(ppq))));
        smf.tracks = tracks;
        let mut out = Vec::new();
        smf.write_std(&mut out).unwrap();
        out
    }

    #[test]
    fn note_on_with_zero_velocity_closes_the_note() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![on(0, 0, 60, 90), on(480, 0, 60, 0)]],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        assert_eq!(
            d.notes,
            vec![RawNote {
                tick: 0,
                dur: 480,
                pitch: 60
            }]
        );
        assert!(d.warnings.is_empty());
    }

    #[test]
    fn same_pitch_overlaps_are_paired_first_in_first_out() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![
                on(0, 0, 60, 90),
                on(100, 0, 60, 90),
                off(100, 0, 60),
                off(100, 0, 60),
            ]],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        let durs: Vec<u64> = d.notes.iter().map(|n| n.dur).collect();
        assert_eq!(durs, vec![200, 200]);
    }

    #[test]
    fn unclosed_note_is_closed_at_track_end_with_warning() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![on(0, 0, 60, 90), meta(960, MetaMessage::EndOfTrack)]],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        assert_eq!(d.notes[0].dur, 960);
        assert_eq!(d.warnings[0].code, WarningCode::UnclosedNote);
    }

    #[test]
    fn missing_tempo_and_time_signature_default_to_120bpm_and_4_4() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![on(0, 0, 60, 90), off(480, 0, 60)]],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        assert_eq!(
            d.tempo,
            vec![TempoChange {
                tick: 0,
                bpm: 120.0
            }]
        );
        assert_eq!(
            d.time_signatures,
            vec![TimeSignatureChange {
                tick: 0,
                num: 4,
                den: 4
            }]
        );
    }

    #[test]
    fn later_event_wins_at_the_same_tick() {
        let bytes = build(
            midly::Format::Parallel,
            480,
            vec![
                vec![
                    meta(0, MetaMessage::Tempo(u24::from(500_000))),
                    meta(0, MetaMessage::Tempo(u24::from(1_000_000))),
                ],
                vec![on(0, 0, 60, 90), off(480, 0, 60)],
            ],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        assert_eq!(d.tempo, vec![TempoChange { tick: 0, bpm: 60.0 }]);
    }

    #[test]
    fn invalid_tempo_and_time_signature_are_ignored_with_warnings() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![
                meta(0, MetaMessage::Tempo(u24::from(0))),
                meta(0, MetaMessage::TimeSignature(0, 2, 24, 8)),
                meta(0, MetaMessage::TimeSignature(4, 7, 24, 8)),
                on(0, 0, 60, 90),
                off(480, 0, 60),
            ]],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        let codes: Vec<WarningCode> = d.warnings.iter().map(|w| w.code).collect();
        assert_eq!(
            codes,
            vec![
                WarningCode::InvalidTempo,
                WarningCode::InvalidTimeSignature,
                WarningCode::InvalidTimeSignature
            ]
        );
        assert_eq!(d.tempo.len(), 1);
        assert_eq!(d.time_signatures.len(), 1);
    }

    #[test]
    fn default_track_is_the_one_with_most_notes_and_warns() {
        let bytes = build(
            midly::Format::Parallel,
            480,
            vec![
                vec![on(0, 0, 60, 90), off(480, 0, 60)],
                vec![
                    on(0, 0, 60, 90),
                    off(240, 0, 60),
                    on(0, 0, 62, 90),
                    off(240, 0, 62),
                ],
            ],
        );
        let d = read_smf(&bytes, &AnalyzeOptions::default()).unwrap();
        assert_eq!(d.track.index, 1);
        assert_eq!(d.warnings[0].code, WarningCode::MultipleNoteTracks);
    }

    #[test]
    fn channel_filter_keeps_only_that_channel() {
        let bytes = build(
            midly::Format::SingleTrack,
            480,
            vec![vec![
                on(0, 0, 60, 90),
                off(480, 0, 60),
                on(0, 1, 72, 90),
                off(480, 1, 72),
            ]],
        );
        let opts = AnalyzeOptions {
            channel: Some(1),
            ..AnalyzeOptions::default()
        };
        let d = read_smf(&bytes, &opts).unwrap();
        assert_eq!(d.notes.len(), 1);
        assert_eq!(d.notes[0].pitch, 72);
    }

    #[test]
    fn zero_ppq_is_rejected() {
        let bytes = build(midly::Format::SingleTrack, 0, vec![vec![]]);
        assert!(matches!(
            read_smf(&bytes, &AnalyzeOptions::default()),
            Err(MelodyError::InvalidPpq)
        ));
    }
}
