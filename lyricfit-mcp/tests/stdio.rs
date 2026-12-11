//! バイナリを起動し、stdio の JSON-RPC（改行区切り）でツールを一通り呼ぶ。

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);

struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
}

impl Client {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lyricfit-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("サーバーを起動できる");
        let stdin = child.stdin.take().expect("stdin がある");
        let stdout = child.stdout.take().expect("stdout がある");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").expect("書ける");
        self.stdin.flush().expect("flush できる");
    }

    fn notify(&mut self, method: &str) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method }));
    }

    /// 応答が返るまで読む。タイムアウトしたらテストを失敗させる。
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self
                .lines
                .recv_timeout(TIMEOUT)
                .unwrap_or_else(|e| panic!("{method} の応答を待てませんでした: {e}"));
            // stdout に JSON-RPC 以外が混ざっていないこと
            let value: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("stdout に JSON でない行があります: {line}: {e}"));
            if value.get("id") == Some(&json!(id)) {
                assert!(value.get("error").is_none(), "{method}: {value}");
                return value["result"].clone();
            }
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 8 分音符 6 つ、2 分休符、4 分音符 4 つ（フレーズ 2 つ）の SMF（PPQ 480、4/4、120 BPM）。
fn write_sample_smf(path: &Path) {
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
    let mut notes: Vec<(u32, u32)> = vec![(0, 240); 6];
    notes.push((960, 480));
    notes.extend([(0, 480); 3]);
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
    std::fs::write(path, out).expect("SMF を保存できる");
}

fn text_of(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn tools_work_end_to_end_over_stdio() {
    let dir = tempfile::tempdir().expect("tempdir");
    let midi = dir.path().join("vocal.mid");
    write_sample_smf(&midi);
    let midi = midi.display().to_string();
    let out_dir = dir.path().join("out").display().to_string();

    let mut c = Client::spawn();
    let init = c.request(
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "stdio-test", "version": "0" }
        }),
    );
    assert!(init["capabilities"]["tools"].is_object(), "{init}");
    c.notify("notifications/initialized");

    let listed = c.request("tools/list", json!({}));
    let tools = listed["tools"].as_array().expect("tools");
    let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "analyze_melody",
            "check_lyrics",
            "export_alignment",
            "list_export_formats"
        ]
    );
    let check = tools
        .iter()
        .find(|t| t["name"] == "check_lyrics")
        .expect("check_lyrics");
    for key in ["midi_path", "melody", "lines", "must_include"] {
        assert!(
            check["inputSchema"]["properties"][key].is_object(),
            "inputSchema に {key} がありません: {}",
            check["inputSchema"]
        );
    }

    let analyzed = c.call("analyze_melody", json!({ "midi_path": midi }));
    assert_eq!(analyzed["isError"], json!(false), "{analyzed}");
    assert_eq!(
        analyzed["structuredContent"]["phrases"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{analyzed}"
    );
    assert!(
        analyzed["structuredContent"]["phrases"][0]["groups"].is_array(),
        "{analyzed}"
    );

    let lines = json!([
        { "phrase": 0, "text": "あめをわたす" },
        { "phrase": 1, "text": "Twinkle twinkle", "language": "en" }
    ]);
    let checked = c.call(
        "check_lyrics",
        json!({
            "midi_path": midi,
            "lines": lines,
            "must_include": [{ "text": "そら" }]
        }),
    );
    assert_eq!(checked["isError"], json!(false), "{checked}");
    assert!(
        checked["structuredContent"]["lines"][0]["fit"]["notes"].is_u64(),
        "{checked}"
    );
    let violations = checked["structuredContent"]["violations"]
        .as_array()
        .expect("violations");
    assert!(
        violations
            .iter()
            .any(|v| v["code"] == "MISSING_REQUIRED_PHRASE"),
        "{violations:?}"
    );

    let bad = c.call(
        "check_lyrics",
        json!({ "midi_path": midi, "lines": [{ "phrase": 9, "text": "あ" }] }),
    );
    assert_eq!(bad["isError"], json!(true), "{bad}");
    assert!(
        text_of(&bad).contains("フレーズ 9 が見つかりません"),
        "{bad}"
    );

    let formats = c.call("list_export_formats", json!({}));
    assert_eq!(formats["isError"], json!(false), "{formats}");
    let ids: Vec<&str> = formats["structuredContent"]["formats"]
        .as_array()
        .expect("formats")
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect();
    assert_eq!(ids, ["csv", "json", "musicxml", "smf-lyrics", "text"]);

    let export_args = json!({
        "midi_path": midi,
        "lines": lines,
        "format": "csv",
        "output_dir": out_dir,
        "file_stem": "verse1"
    });
    let exported = c.call("export_alignment", export_args.clone());
    assert_eq!(exported["isError"], json!(false), "{exported}");
    let written = Path::new(&out_dir).join("verse1.csv");
    assert_eq!(
        exported["structuredContent"]["files"],
        json!([written.display().to_string()])
    );
    let csv = std::fs::read_to_string(&written).expect("CSV ができている");
    assert!(
        csv.starts_with("phrase,idx,tick,dur,pitch,kind,surface,reading,syllabic,lang"),
        "{csv}"
    );

    let again = c.call("export_alignment", export_args);
    assert_eq!(again["isError"], json!(true), "{again}");
    assert!(text_of(&again).contains("overwrite"), "{again}");
}
