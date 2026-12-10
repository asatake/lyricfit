//! `fixtures/public/` の自作 MIDI（ふるさと、Twinkle Twinkle Little Star）を書き出す。
//!
//! 実行: `cargo run -p lyricfit-core --example make_public_fixtures`

use std::error::Error;
use std::path::Path;

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

const PPQ: u16 = 480;
const E: u32 = 240;
const Q: u32 = 480;
const DQ: u32 = 720;
const H: u32 = 960;

/// `None` の音高は休符。
type Step = (Option<u8>, u32);

fn note(pitch: u8, dur: u32) -> Step {
    (Some(pitch), dur)
}

fn rest(dur: u32) -> Step {
    (None, dur)
}

fn build(
    name: &str,
    bpm: u32,
    time_sig: (u8, u8),
    steps: &[Step],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut events: Vec<TrackEvent<'_>> = vec![
        TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
        },
        TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::from(60_000_000 / bpm))),
        },
        TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::TimeSignature(time_sig.0, time_sig.1, 24, 8)),
        },
    ];
    let mut pending_rest = 0;
    for &(pitch, dur) in steps {
        let Some(key) = pitch else {
            pending_rest += dur;
            continue;
        };
        let channel = u4::from(0);
        events.push(TrackEvent {
            delta: u28::from(pending_rest),
            kind: TrackEventKind::Midi {
                channel,
                message: MidiMessage::NoteOn {
                    key: u7::from(key),
                    vel: u7::from(100),
                },
            },
        });
        events.push(TrackEvent {
            delta: u28::from(dur),
            kind: TrackEventKind::Midi {
                channel,
                message: MidiMessage::NoteOff {
                    key: u7::from(key),
                    vel: u7::from(0),
                },
            },
        });
        pending_rest = 0;
    }
    events.push(TrackEvent {
        delta: u28::from(pending_rest),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    let mut smf = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(u15::from(PPQ)),
    ));
    smf.tracks.push(events);
    let mut out = Vec::new();
    smf.write_std(&mut out)?;
    Ok(out)
}

/// 「故郷」1 番。ト長調、3/4、四分音符 = 80。
fn furusato() -> Vec<Step> {
    // 階名: do=G4 re=A4 mi=B4 fa=C5 so=D5 la=E5、低い ti=F#4、低い so=D4
    let (d, r, m, f, s, l, lt, ls) = (67, 69, 71, 72, 74, 76, 66, 62);
    vec![
        // 1 小節目から 4 小節目
        note(d, Q),
        note(d, Q),
        note(d, Q),
        note(r, DQ),
        note(m, E),
        note(r, Q),
        note(m, Q),
        note(m, Q),
        note(f, Q),
        note(s, H),
        rest(Q),
        // 5 小節目から 8 小節目
        note(f, Q),
        note(s, Q),
        note(l, Q),
        note(m, DQ),
        note(f, E),
        note(m, Q),
        note(r, Q),
        note(r, Q),
        note(lt, Q),
        note(d, H),
        rest(Q),
        // 9 小節目から 12 小節目
        note(r, E),
        note(d, E),
        note(r, Q),
        note(ls, Q),
        note(d, E),
        note(r, E),
        note(m, Q),
        note(m, Q),
        note(f, E),
        note(m, E),
        note(f, DQ),
        note(l, E),
        note(s, E),
        note(f, E),
        note(m, Q),
        rest(Q),
        // 13 小節目から 16 小節目
        note(s, Q),
        note(s, Q),
        note(s, Q),
        note(d, DQ),
        note(r, E),
        note(m, Q),
        note(f, Q),
        note(f, Q),
        note(r, Q),
        note(d, H),
        rest(Q),
    ]
}

/// 「きらきら星」。ハ長調、4/4、四分音符 = 100。
fn twinkle() -> Vec<Step> {
    let a = [60, 60, 67, 67, 69, 69, 67];
    let b = [65, 65, 64, 64, 62, 62, 60];
    let c = [67, 67, 65, 65, 64, 64, 62];
    let mut steps = Vec::new();
    for line in [a, b, c, c, a, b] {
        for (i, &p) in line.iter().enumerate() {
            steps.push(note(p, if i == 6 { H } else { Q }));
        }
    }
    steps
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/public");
    std::fs::create_dir_all(&dir)?;
    let songs = [
        ("furusato.mid", build("Furusato", 80, (3, 2), &furusato())?),
        ("twinkle.mid", build("Twinkle", 100, (4, 2), &twinkle())?),
    ];
    for (file, bytes) in songs {
        let path = dir.join(file);
        std::fs::write(&path, bytes)?;
        println!("{}", path.display());
    }
    Ok(())
}
