//! テスト用の SMF を組み立てるビルダー。時刻はすべて絶対 tick で指定する。

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

enum Ev {
    Tempo(u32),
    TimeSig { num: u8, den_pow2: u8 },
    NoteOn { ch: u8, key: u8, vel: u8 },
    NoteOff { ch: u8, key: u8 },
    End,
}

impl Ev {
    /// 同じ tick 内の並び順。メタ、NoteOff、NoteOn、EndOfTrack の順にする。
    fn rank(&self) -> u8 {
        match self {
            Ev::Tempo(_) | Ev::TimeSig { .. } => 0,
            Ev::NoteOff { .. } => 1,
            Ev::NoteOn { .. } => 2,
            Ev::End => 3,
        }
    }
}

#[derive(Default)]
pub struct TrackBuilder {
    name: Option<String>,
    events: Vec<(u64, Ev)>,
}

impl TrackBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(name.to_string());
        self
    }

    pub fn tempo_micros(mut self, tick: u64, micros_per_quarter: u32) -> Self {
        self.events.push((tick, Ev::Tempo(micros_per_quarter)));
        self
    }

    /// 拍子。分母は 2 の累乗の指数で指定する（4 分音符なら 2、8 分音符なら 3）。
    pub fn time_sig(mut self, tick: u64, num: u8, den_pow2: u8) -> Self {
        self.events.push((tick, Ev::TimeSig { num, den_pow2 }));
        self
    }

    pub fn note(self, tick: u64, dur: u64, key: u8) -> Self {
        self.note_ch(0, tick, dur, key)
    }

    pub fn note_ch(self, ch: u8, tick: u64, dur: u64, key: u8) -> Self {
        self.note_on(ch, tick, key, 90)
            .note_off(ch, tick + dur, key)
    }

    pub fn note_on(mut self, ch: u8, tick: u64, key: u8, vel: u8) -> Self {
        self.events.push((tick, Ev::NoteOn { ch, key, vel }));
        self
    }

    pub fn note_off(mut self, ch: u8, tick: u64, key: u8) -> Self {
        self.events.push((tick, Ev::NoteOff { ch, key }));
        self
    }

    pub fn end(mut self, tick: u64) -> Self {
        self.events.push((tick, Ev::End));
        self
    }

    fn to_events(&self) -> Vec<TrackEvent<'_>> {
        let mut sorted: Vec<&(u64, Ev)> = self.events.iter().collect();
        sorted.sort_by_key(|(tick, ev)| (*tick, ev.rank()));

        let mut out = Vec::new();
        if let Some(name) = &self.name {
            out.push(TrackEvent {
                delta: u28::from(0),
                kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
            });
        }
        let mut prev = 0u64;
        for (tick, ev) in sorted {
            let delta = u32::try_from(tick - prev).unwrap();
            prev = *tick;
            let kind = match ev {
                Ev::Tempo(us) => TrackEventKind::Meta(MetaMessage::Tempo(u24::from(*us))),
                Ev::TimeSig { num, den_pow2 } => {
                    TrackEventKind::Meta(MetaMessage::TimeSignature(*num, *den_pow2, 24, 8))
                }
                Ev::NoteOn { ch, key, vel } => TrackEventKind::Midi {
                    channel: u4::from(*ch),
                    message: MidiMessage::NoteOn {
                        key: u7::from(*key),
                        vel: u7::from(*vel),
                    },
                },
                Ev::NoteOff { ch, key } => TrackEventKind::Midi {
                    channel: u4::from(*ch),
                    message: MidiMessage::NoteOff {
                        key: u7::from(*key),
                        vel: u7::from(0),
                    },
                },
                Ev::End => TrackEventKind::Meta(MetaMessage::EndOfTrack),
            };
            out.push(TrackEvent {
                delta: u28::from(delta),
                kind,
            });
        }
        out
    }
}

pub struct SmfBuilder {
    format: Format,
    ppq: u16,
    tracks: Vec<TrackBuilder>,
}

impl SmfBuilder {
    pub fn new(format: Format, ppq: u16) -> Self {
        Self {
            format,
            ppq,
            tracks: Vec::new(),
        }
    }

    pub fn track(mut self, track: TrackBuilder) -> Self {
        self.tracks.push(track);
        self
    }

    pub fn build(&self) -> Vec<u8> {
        self.write(Timing::Metrical(u15::from(self.ppq)))
    }

    /// SMPTE タイムコード形式のタイミングで書き出す。
    pub fn build_timecode(&self) -> Vec<u8> {
        self.write(Timing::Timecode(midly::Fps::Fps25, 40))
    }

    fn write(&self, timing: Timing) -> Vec<u8> {
        let mut smf = Smf::new(Header::new(self.format, timing));
        smf.tracks = self.tracks.iter().map(TrackBuilder::to_events).collect();
        let mut out = Vec::new();
        smf.write_std(&mut out).unwrap();
        out
    }
}

/// SMF の全イベントを（tick、トラック、内容）の行にする。スナップショット用。
#[allow(dead_code)]
pub fn dump_smf(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let text = |b: &[u8]| match std::str::from_utf8(b) {
        Ok(s) => format!("{s:?}"),
        Err(_) => format!("{b:02X?}"),
    };
    let smf = Smf::parse(bytes).expect("SMF を読めること");
    let Timing::Metrical(ppq) = smf.header.timing else {
        panic!("Metrical のはず");
    };
    let mut out = format!("format={:?} ppq={ppq}\n", smf.header.format);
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
                TrackEventKind::Meta(MetaMessage::Lyric(b)) => format!("Lyric {}", text(b)),
                TrackEventKind::Meta(MetaMessage::TrackName(b)) => format!("TrackName {}", text(b)),
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => format!("Tempo {us}"),
                TrackEventKind::Meta(MetaMessage::TimeSignature(n, d, c, b)) => {
                    format!("TimeSignature {n}/{} clocks{c} 32nds{b}", 1u32 << d)
                }
                TrackEventKind::Meta(MetaMessage::EndOfTrack) => "EndOfTrack".to_string(),
                other => format!("{other:?}"),
            };
            writeln!(out, "{tick:>6} t{t} {desc}").expect("String への書き込み");
        }
    }
    out
}
