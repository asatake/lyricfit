//! MusicXML（パートワイズ、1 パート）。歌声合成ソフトが歌詞付きの旋律として取り込める。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::align::SegmentKind;
use crate::lang::Language;
use crate::melody::{BarSpan, MeterMap};

use super::kana::{RomajiState, to_hiragana, to_romaji};
use super::quantize;
use super::{
    AlignedScore, Capability, ExportError, ExportReport, ExportSink, ExportStatus, Exporter,
    ExporterInfo, ScoreWarning, Syllabic, lang_str, options_schema, parse_options,
    warnings_with_omitted,
};

/// MusicXML の `divisions` の上限（仕様の推奨値）。
const MAX_DIVISIONS: u64 = 16383;
/// 書き出す小節数の上限。極端に離れた音符で、休符だけの巨大なファイルを作らないため。
const MAX_MEASURES: usize = 10_000;

/// 日本語の読みの書き方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JapaneseScript {
    /// ひらがな（既定）
    #[default]
    Hiragana,
    /// カタカナ
    Katakana,
    /// ローマ字（小文字、ヘボン式寄り）
    Romaji,
}

/// 音符を伸ばす（hold）箇所の歌詞の書き方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoldStyle {
    /// 直前の歌詞に延長線（extend）をつなぐ（既定）
    #[default]
    Extend,
    /// 伸ばす音符に「-」を書く
    Dash,
    /// 伸ばす音符に長音を書く（日本語は「ー」、英語は「-」）
    LongVowel,
}

/// 歌詞を載せない音符（歌詞の行で使わなかった音符）の扱い。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnsungNotes {
    /// 休符にする（既定）。歌詞の無い音符を「la」などで歌うソフトがあるため
    #[default]
    Rest,
    /// 音高を残し、歌詞を付けない
    Note,
}

/// musicxml 形式のオプション。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MusicXmlOptions {
    /// 日本語の読みの書き方。省略時は hiragana
    pub japanese: JapaneseScript,
    /// 音符を伸ばす箇所の歌詞の書き方。省略時は extend
    pub hold: HoldStyle,
    /// 歌詞を載せない音符の扱い。省略時は rest
    pub unsung_notes: UnsungNotes,
    /// 音符の始まりと終わりを 32 分音符と 16 分音符の 3 連の格子に吸着させる許容幅（4 分音符単位）。
    /// DAW の MIDI が数 tick ずれていても、細切れの音符や休符を出さないための設定。
    /// 0 で吸着しない。省略時は 0.0625（64 分音符）で、どの tick も最寄りの格子点から ppq/16 以内にあるため、
    /// 既定ではすべての境界が格子点に寄る
    pub snap_quarters: f64,
}

impl Default for MusicXmlOptions {
    fn default() -> Self {
        Self {
            japanese: JapaneseScript::default(),
            hold: HoldStyle::default(),
            unsung_notes: UnsungNotes::default(),
            snap_quarters: DEFAULT_SNAP_QUARTERS,
        }
    }
}

const DEFAULT_SNAP_QUARTERS: f64 = 0.0625;

pub struct MusicXmlExporter;

impl Exporter for MusicXmlExporter {
    fn id(&self) -> &'static str {
        "musicxml"
    }

    fn info(&self) -> ExporterInfo {
        ExporterInfo {
            id: self.id().to_string(),
            display_name: "MusicXML（歌声合成ソフト向け）".to_string(),
            extensions: vec!["musicxml".to_string()],
            capabilities: vec![
                Capability::PerNoteLyrics,
                Capability::HoldNotation,
                Capability::Syllabic,
                Capability::TempoMap,
            ],
            options: options_schema::<MusicXmlOptions>(),
            status: ExportStatus::Experimental,
        }
    }

    fn export(
        &self,
        score: &AlignedScore,
        opts: &Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError> {
        let opts: MusicXmlOptions = parse_options(opts)?;
        if !opts.snap_quarters.is_finite() || opts.snap_quarters < 0.0 {
            return Err(ExportError::InvalidOptions(
                "snap_quarters は 0 以上の有限な数で指定してください".to_string(),
            ));
        }
        let rendered = render(score, &opts)?;
        let file = sink.write_file("musicxml", rendered.xml.as_bytes())?;
        let omitted = omitted(
            score,
            &rendered.empty_fragment_words,
            rendered.empty_fragments,
        );
        let omitted: Vec<&str> = omitted.iter().map(String::as_str).collect();
        let warnings: Vec<ScoreWarning> = warnings_with_omitted(score, &omitted);
        Ok(ExportReport {
            files: vec![file],
            warnings,
        })
    }
}

/// MusicXML に出さない情報。入力にあるものだけを挙げる。
fn omitted(score: &AlignedScore, words: &[String], fragments: usize) -> Vec<String> {
    let mut out = Vec::new();
    if score
        .notes
        .iter()
        .any(|n| n.lyric.as_ref().is_some_and(|l| !l.surface.is_empty()))
    {
        out.push("表記".to_string());
    }
    if !score.notes.is_empty() {
        out.push("フレーズ番号".to_string());
    }
    if fragments > 0 {
        if words.is_empty() {
            out.push("綴りが空の音節".to_string());
        } else {
            out.push(format!("綴りが空の音節（{}）", words.join("、")));
        }
    }
    out
}

fn unsupported<T>(msg: impl Into<String>) -> Result<T, ExportError> {
    Err(ExportError::Unsupported(msg.into()))
}

struct Rendered {
    xml: String,
    /// 綴りが空で、hold と同じ扱いにした音節の語（重複なし、出現順）
    empty_fragment_words: Vec<String>,
    empty_fragments: usize,
}

fn render(score: &AlignedScore, opts: &MusicXmlOptions) -> Result<Rendered, ExportError> {
    validate(score)?;
    let snapped = snap_score(score, opts);
    let score = &snapped;
    let end = validate(score)?;
    let bars = compute_bars(score, end)?;
    let scale = tick_scale(score, &bars, end)?;
    let resolved = resolve_lyrics(score, opts);
    let measures = build_measures(score, &bars, &resolved.notes, end)?;
    let xml = write_document(&measures, &resolved.notes, score.ppq, scale);
    Ok(Rendered {
        xml,
        empty_fragment_words: resolved.words,
        empty_fragments: resolved.fragments,
    })
}

// ---------------------------------------------------------------- 検証と小節

/// 音符の境界を格子に吸着させた写しを返す。元の `score` は変えない。
/// 吸着後の入力も `validate` を通すので、不正な結果は XML になる前にエラーになる。
fn snap_score(score: &AlignedScore, opts: &MusicXmlOptions) -> AlignedScore {
    let tol = quantize::quarters_to_ticks(opts.snap_quarters, score.ppq);
    let spans: Vec<(u64, u64)> = score.notes.iter().map(|n| (n.tick, n.dur)).collect();
    let snapped = quantize::snap_notes(&spans, score.ppq, tol);
    let mut out = score.clone();
    for (n, (tick, dur)) in out.notes.iter_mut().zip(snapped) {
        n.tick = tick;
        n.dur = dur;
    }
    out
}

/// 壊れた入力を弾き、最後の音符の終わりの tick を返す。
fn validate(score: &AlignedScore) -> Result<u64, ExportError> {
    if score.ppq == 0 {
        return unsupported("ppq が 0 のため、tick を拍に直せません");
    }
    if score.notes.is_empty() {
        return unsupported("音符が 1 つも無いため、書き出す内容がありません");
    }
    let mut cursor = 0u64;
    for (i, n) in score.notes.iter().enumerate() {
        if n.dur == 0 {
            return unsupported(format!("{} 番目の音符の長さが 0 です", i + 1));
        }
        if n.pitch > 127 {
            return unsupported(format!(
                "{} 番目の音符の音高 {} が MIDI の範囲外です",
                i + 1,
                n.pitch
            ));
        }
        if n.tick < cursor {
            return unsupported(format!(
                "{} 番目の音符が前の音符と重なっているか、順序が逆です",
                i + 1
            ));
        }
        let Some(next) = n.tick.checked_add(n.dur) else {
            return unsupported(format!("{} 番目の音符の終わりが大きすぎます", i + 1));
        };
        cursor = next;
    }
    if score
        .tempo
        .iter()
        .any(|t| !t.bpm.is_finite() || t.bpm <= 0.0)
    {
        return unsupported("テンポが正の有限な値ではありません");
    }
    Ok(cursor)
}

/// 拍子の格子だけで小節を区切る。`AlignedNote::bar` は吸着で次の小節に寄ることがあるため使わない。
fn compute_bars(score: &AlignedScore, end: u64) -> Result<Vec<BarSpan>, ExportError> {
    let meter = MeterMap::new(&score.time_signatures, score.ppq, 0, 0, &[]);
    let Some(bars) = meter.bars_until(end) else {
        return unsupported("小節線が整数の tick にならない拍子か、小節数が多すぎます");
    };
    if bars.len() > MAX_MEASURES {
        return unsupported(format!(
            "小節数が {MAX_MEASURES} を超えるため書き出せません"
        ));
    }
    let mut expected = 0;
    for b in &bars {
        if b.start != expected || b.end <= b.start {
            return unsupported("拍子の変更位置が昇順でないため、小節を区切れません");
        }
        expected = b.end;
    }
    if expected < end {
        return unsupported("小節が音符の終わりまで届きません");
    }
    Ok(bars)
}

fn gcd(a: u64, b: u64) -> u64 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// tick を割る数。`divisions` を ppq のまま使えるなら 1。
///
/// 16383 を超える ppq は、全 tick の最大公約数で縮める。それでも超えるならエラー。
fn tick_scale(score: &AlignedScore, bars: &[BarSpan], end: u64) -> Result<u64, ExportError> {
    let ppq = u64::from(score.ppq);
    if ppq <= MAX_DIVISIONS {
        return Ok(1);
    }
    let mut g = ppq;
    for n in &score.notes {
        g = gcd(g, gcd(n.tick, n.dur));
    }
    for b in bars {
        g = gcd(g, gcd(b.start, b.end));
    }
    for t in score.tempo.iter().filter(|t| t.tick < end) {
        g = gcd(g, t.tick);
    }
    if ppq / g > MAX_DIVISIONS {
        return unsupported(format!(
            "ppq {ppq} は divisions の上限 {MAX_DIVISIONS} に収まりません"
        ));
    }
    Ok(g)
}

// ---------------------------------------------------------------- 歌詞

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Extend {
    Start,
    Continue,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TextSpec {
    text: String,
    lang: &'static str,
    syllabic: Option<Syllabic>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LyricSpec {
    text: Option<TextSpec>,
    extend: Option<Extend>,
}

/// 音符 1 つの書き方。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct NoteSpec {
    /// 休符として書く
    rest: bool,
    lyric: Option<LyricSpec>,
}

#[derive(Debug)]
enum Role {
    Silent,
    Text(TextSpec),
    Hold(Language),
}

struct Resolved {
    notes: Vec<NoteSpec>,
    words: Vec<String>,
    fragments: usize,
}

fn resolve_lyrics(score: &AlignedScore, opts: &MusicXmlOptions) -> Resolved {
    let mut roles: Vec<Role> = Vec::with_capacity(score.notes.len());
    let mut rest_flags: Vec<bool> = Vec::with_capacity(score.notes.len());
    let mut words: Vec<String> = Vec::new();
    let mut fragments = 0usize;
    let mut last_surface = "";
    let mut romaji = RomajiState::default();
    let mut prev_phrase = None;
    // 伸ばしの `lang` は行の言語なので、日英混在の行では伸ばす元の語の言語と食い違う
    let mut sung_lang: Option<Language> = None;

    for n in &score.notes {
        if prev_phrase != Some(n.phrase) {
            romaji = RomajiState::default();
            prev_phrase = Some(n.phrase);
            sung_lang = None;
        }
        let Some(l) = &n.lyric else {
            roles.push(Role::Silent);
            rest_flags.push(false);
            continue;
        };
        if !l.surface.is_empty() {
            last_surface = &l.surface;
        }
        let (role, rest) = match l.kind {
            SegmentKind::Rest => (Role::Silent, opts.unsung_notes == UnsungNotes::Rest),
            SegmentKind::Hold => (Role::Hold(sung_lang.unwrap_or(l.lang)), false),
            SegmentKind::Normal | SegmentKind::SplitContinuation if l.reading.is_empty() => {
                fragments += 1;
                if !last_surface.is_empty() && !words.iter().any(|w| w == last_surface) {
                    words.push(last_surface.to_string());
                }
                // 語が閉じないと、前の音節が次の語につながってしまう
                if matches!(l.syllabic, Some(Syllabic::End)) {
                    close_open_word(&mut roles);
                }
                (Role::Hold(l.lang), false)
            }
            SegmentKind::Normal | SegmentKind::SplitContinuation => {
                sung_lang = Some(l.lang);
                let text = match (l.lang, opts.japanese) {
                    (Language::Ja, JapaneseScript::Hiragana) => to_hiragana(&l.reading),
                    (Language::Ja, JapaneseScript::Romaji) => to_romaji(&l.reading, &mut romaji),
                    _ => l.reading.clone(),
                };
                (
                    Role::Text(TextSpec {
                        text,
                        lang: lang_str(l.lang),
                        // Synthesizer V は begin..end を 1 語として先頭の音符に寄せる。日本語は 1 音符 1 かななので語をつながない
                        syllabic: match l.lang {
                            Language::Ja => Some(Syllabic::Single),
                            _ => l.syllabic,
                        },
                    }),
                    false,
                )
            }
        };
        roles.push(role);
        rest_flags.push(rest);
    }

    let mut notes = Vec::with_capacity(roles.len());
    let mut chain = false;
    for (i, role) in roles.iter().enumerate() {
        let next_is_hold = matches!(roles.get(i + 1), Some(Role::Hold(_)));
        let lyric = match role {
            Role::Silent => {
                chain = false;
                None
            }
            Role::Text(t) => {
                chain = true;
                let extend =
                    (opts.hold == HoldStyle::Extend && next_is_hold).then_some(Extend::Start);
                Some(LyricSpec {
                    text: Some(t.clone()),
                    extend,
                })
            }
            Role::Hold(lang) => match opts.hold {
                HoldStyle::Extend => {
                    let spec = chain.then_some(LyricSpec {
                        text: None,
                        extend: Some(if next_is_hold {
                            Extend::Continue
                        } else {
                            Extend::Stop
                        }),
                    });
                    chain = chain && next_is_hold;
                    spec
                }
                HoldStyle::Dash | HoldStyle::LongVowel => {
                    chain = false;
                    let text = if opts.hold == HoldStyle::LongVowel && *lang == Language::Ja {
                        "ー"
                    } else {
                        "-"
                    };
                    Some(LyricSpec {
                        text: Some(TextSpec {
                            text: text.to_string(),
                            lang: lang_str(*lang),
                            syllabic: None,
                        }),
                        extend: None,
                    })
                }
            },
        };
        notes.push(NoteSpec {
            rest: rest_flags.get(i).copied().unwrap_or(false),
            lyric,
        });
    }
    Resolved {
        notes,
        words,
        fragments,
    }
}

/// 直前の語の最後の音節が hold になったとき、その手前の音節を語の末尾にする。
fn close_open_word(roles: &mut [Role]) {
    for role in roles.iter_mut().rev() {
        match role {
            Role::Silent => return,
            Role::Hold(_) => {}
            Role::Text(t) => {
                t.syllabic = match t.syllabic {
                    Some(Syllabic::Begin) => Some(Syllabic::Single),
                    Some(Syllabic::Middle) => Some(Syllabic::End),
                    other => other,
                };
                return;
            }
        }
    }
}

// ---------------------------------------------------------------- 小節ごとの音符・休符

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Rest,
    Note {
        pitch: u8,
        tie_stop: bool,
        tie_start: bool,
        /// 歌詞を持つのは、音符の最初の片だけ
        lyric_of: Option<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    start: u64,
    end: u64,
    kind: PieceKind,
}

#[derive(Debug, Clone, PartialEq)]
struct Direction {
    /// `Measure::pieces` の何番目の片の前に置くか
    piece: usize,
    /// 片の先頭からのずれ（tick）
    offset: u64,
    bpm: f64,
}

#[derive(Debug, Clone)]
struct Measure {
    bar: BarSpan,
    pieces: Vec<Piece>,
    directions: Vec<Direction>,
}

fn build_measures(
    score: &AlignedScore,
    bars: &[BarSpan],
    specs: &[NoteSpec],
    end: u64,
) -> Result<Vec<Measure>, ExportError> {
    let mut measures: Vec<Measure> = bars
        .iter()
        .map(|&bar| Measure {
            bar,
            pieces: Vec::new(),
            directions: Vec::new(),
        })
        .collect();
    let total_end = bars.last().map_or(0, |b| b.end);

    let mut cursor = 0u64;
    for (i, n) in score.notes.iter().enumerate() {
        if n.tick > cursor {
            split_into_bars(&mut measures, cursor, n.tick, |_, _, _| PieceKind::Rest)?;
        }
        let rest = specs.get(i).is_some_and(|s| s.rest);
        let note_end = n.tick + n.dur;
        let pitch = n.pitch;
        split_into_bars(&mut measures, n.tick, note_end, |first, last, _| {
            if rest {
                PieceKind::Rest
            } else {
                PieceKind::Note {
                    pitch,
                    tie_stop: !first,
                    tie_start: !last,
                    lyric_of: first.then_some(i),
                }
            }
        })?;
        cursor = note_end;
    }
    if cursor < total_end {
        split_into_bars(&mut measures, cursor, total_end, |_, _, _| PieceKind::Rest)?;
    }

    for m in &mut measures {
        merge_rests(&mut m.pieces);
    }

    for t in score.tempo.iter().filter(|t| t.tick < end) {
        let mi = measures.partition_point(|m| m.bar.end <= t.tick);
        let Some(m) = measures.get_mut(mi) else {
            continue;
        };
        let Some(pi) = m
            .pieces
            .iter()
            .position(|p| p.start <= t.tick && t.tick < p.end)
        else {
            continue;
        };
        let offset = t.tick - m.pieces[pi].start;
        m.directions.push(Direction {
            piece: pi,
            offset,
            bpm: t.bpm,
        });
    }
    Ok(measures)
}

/// `[start, end)` を小節線で切り、各小節に片を足す。`kind` には（最初の片か、最後の片か、小節の添字）を渡す。
fn split_into_bars(
    measures: &mut [Measure],
    start: u64,
    end: u64,
    kind: impl Fn(bool, bool, usize) -> PieceKind,
) -> Result<(), ExportError> {
    let mut mi = measures.partition_point(|m| m.bar.end <= start);
    let mut s = start;
    while s < end {
        let Some(m) = measures.get_mut(mi) else {
            return unsupported("音符が小節の範囲を超えています");
        };
        let e = end.min(m.bar.end);
        m.pieces.push(Piece {
            start: s,
            end: e,
            kind: kind(s == start, e == end, mi),
        });
        s = e;
        mi += 1;
    }
    Ok(())
}

fn merge_rests(pieces: &mut Vec<Piece>) {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    for &p in pieces.iter() {
        match out.last_mut() {
            Some(last) if last.kind == PieceKind::Rest && p.kind == PieceKind::Rest => {
                last.end = p.end;
            }
            _ => out.push(p),
        }
    }
    *pieces = out;
}

// ---------------------------------------------------------------- XML

struct Xml {
    out: String,
    depth: usize,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

impl Xml {
    fn new() -> Self {
        Self {
            out: String::new(),
            depth: 0,
        }
    }

    fn raw(&mut self, line: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn tag(name: &str, attrs: &[(&str, &str)]) -> String {
        let mut s = name.to_string();
        for (k, v) in attrs {
            s.push_str(&format!(" {k}=\"{}\"", escape(v)));
        }
        s
    }

    fn open(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.raw(&format!("<{}>", Self::tag(name, attrs)));
        self.depth += 1;
    }

    fn close(&mut self, name: &str) {
        self.depth = self.depth.saturating_sub(1);
        self.raw(&format!("</{name}>"));
    }

    fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.raw(&format!("<{}/>", Self::tag(name, attrs)));
    }

    fn leaf(&mut self, name: &str, attrs: &[(&str, &str)], text: &str) {
        self.raw(&format!(
            "<{}>{}</{name}>",
            Self::tag(name, attrs),
            escape(text)
        ));
    }
}

fn write_document(measures: &[Measure], specs: &[NoteSpec], ppq: u16, scale: u64) -> String {
    let divisions = u64::from(ppq) / scale;
    let mut x = Xml::new();
    x.raw("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    x.raw(
        "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \
         \"http://www.musicxml.org/dtds/partwise.dtd\">",
    );
    x.open("score-partwise", &[("version", "4.0")]);
    x.open("identification", &[]);
    x.open("encoding", &[]);
    x.leaf("software", &[], "lyricfit");
    x.close("encoding");
    x.close("identification");
    x.open("part-list", &[]);
    x.open("score-part", &[("id", "P1")]);
    x.leaf("part-name", &[], "Voice");
    x.close("score-part");
    x.close("part-list");
    x.open("part", &[("id", "P1")]);
    let mut prev_time: Option<(u8, u16)> = None;
    for m in measures {
        write_measure(&mut x, m, specs, divisions, scale, prev_time);
        prev_time = Some((m.bar.num, m.bar.den));
    }
    x.close("part");
    x.close("score-partwise");
    x.out
}

fn write_measure(
    x: &mut Xml,
    m: &Measure,
    specs: &[NoteSpec],
    divisions: u64,
    scale: u64,
    prev_time: Option<(u8, u16)>,
) {
    let d = |t: u64| (t / scale).to_string();
    x.open("measure", &[("number", &m.bar.number.to_string())]);

    let time_changed = prev_time != Some((m.bar.num, m.bar.den));
    if prev_time.is_none() || time_changed {
        x.open("attributes", &[]);
        if prev_time.is_none() {
            x.leaf("divisions", &[], &divisions.to_string());
            x.open("key", &[]);
            x.leaf("fifths", &[], "0");
            x.close("key");
        }
        x.open("time", &[]);
        x.leaf("beats", &[], &m.bar.num.to_string());
        x.leaf("beat-type", &[], &m.bar.den.to_string());
        x.close("time");
        if prev_time.is_none() {
            x.open("clef", &[]);
            x.leaf("sign", &[], "G");
            x.leaf("line", &[], "2");
            x.close("clef");
        }
        x.close("attributes");
    }

    let whole_rest = m.pieces.len() == 1 && m.pieces[0].kind == PieceKind::Rest;
    for (pi, p) in m.pieces.iter().enumerate() {
        for dir in m.directions.iter().filter(|dir| dir.piece == pi) {
            write_tempo(x, dir, scale);
        }
        write_piece(
            x,
            p,
            whole_rest,
            specs,
            divisions,
            &d(p.end - p.start),
            scale,
        );
    }
    x.close("measure");
}

/// 小数 2 桁までで、末尾の 0 を落とす。
fn format_bpm(bpm: f64) -> String {
    let s = format!("{bpm:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn write_tempo(x: &mut Xml, dir: &Direction, scale: u64) {
    let bpm = format_bpm(dir.bpm);
    x.open("direction", &[("placement", "above")]);
    x.open("direction-type", &[]);
    x.open("metronome", &[]);
    x.leaf("beat-unit", &[], "quarter");
    x.leaf("per-minute", &[], &bpm);
    x.close("metronome");
    x.close("direction-type");
    if dir.offset > 0 {
        x.leaf(
            "offset",
            &[("sound", "yes")],
            &(dir.offset / scale).to_string(),
        );
    }
    x.empty("sound", &[("tempo", &bpm)]);
    x.close("direction");
}

const NOTE_TYPES: [(&str, u128); 13] = [
    ("long", 4096),
    ("breve", 2048),
    ("whole", 1024),
    ("half", 512),
    ("quarter", 256),
    ("eighth", 128),
    ("16th", 64),
    ("32nd", 32),
    ("64th", 16),
    ("128th", 8),
    ("256th", 4),
    ("512th", 2),
    ("1024th", 1),
];

/// 長さ（divisions 単位）を「音価 + 付点 0〜3 個」で正確に表せるときだけ返す。
fn note_type(dur: u64, divisions: u64) -> Option<(&'static str, usize)> {
    // 音価は 1/256 拍（四分音符 = 256）単位で比べる
    for (name, unit) in NOTE_TYPES {
        for dots in 0..=3usize {
            let half = 1u128 << dots;
            if unit % half != 0 {
                continue;
            }
            let value = unit * ((half << 1) - 1) / half;
            if u128::from(dur) * 256 == value * u128::from(divisions) {
                return Some((name, dots));
            }
        }
    }
    None
}

const STEPS: [(&str, Option<u8>); 12] = [
    ("C", None),
    ("C", Some(1)),
    ("D", None),
    ("D", Some(1)),
    ("E", None),
    ("F", None),
    ("F", Some(1)),
    ("G", None),
    ("G", Some(1)),
    ("A", None),
    ("A", Some(1)),
    ("B", None),
];

fn write_piece(
    x: &mut Xml,
    p: &Piece,
    whole_rest: bool,
    specs: &[NoteSpec],
    divisions: u64,
    duration: &str,
    scale: u64,
) {
    let dur_div = (p.end - p.start) / scale;
    x.open("note", &[]);
    match p.kind {
        PieceKind::Rest => {
            if whole_rest {
                x.empty("rest", &[("measure", "yes")]);
            } else {
                x.empty("rest", &[]);
            }
        }
        PieceKind::Note { pitch, .. } => {
            let (step, alter) = STEPS
                .get(usize::from(pitch % 12))
                .copied()
                .unwrap_or(("C", None));
            x.open("pitch", &[]);
            x.leaf("step", &[], step);
            if let Some(a) = alter {
                x.leaf("alter", &[], &a.to_string());
            }
            x.leaf("octave", &[], &(i32::from(pitch / 12) - 1).to_string());
            x.close("pitch");
        }
    }
    x.leaf("duration", &[], duration);
    let (tie_stop, tie_start, lyric_of) = match p.kind {
        PieceKind::Note {
            tie_stop,
            tie_start,
            lyric_of,
            ..
        } => (tie_stop, tie_start, lyric_of),
        PieceKind::Rest => (false, false, None),
    };
    if tie_stop {
        x.empty("tie", &[("type", "stop")]);
    }
    if tie_start {
        x.empty("tie", &[("type", "start")]);
    }
    x.leaf("voice", &[], "1");
    if !whole_rest && let Some((name, dots)) = note_type(dur_div, divisions) {
        x.leaf("type", &[], name);
        for _ in 0..dots {
            x.empty("dot", &[]);
        }
    }
    if tie_stop || tie_start {
        x.open("notations", &[]);
        if tie_stop {
            x.empty("tied", &[("type", "stop")]);
        }
        if tie_start {
            x.empty("tied", &[("type", "start")]);
        }
        x.close("notations");
    }
    if let Some(spec) = lyric_of
        .and_then(|i| specs.get(i))
        .and_then(|s| s.lyric.as_ref())
    {
        write_lyric(x, spec);
    }
    x.close("note");
}

fn write_lyric(x: &mut Xml, spec: &LyricSpec) {
    x.open("lyric", &[("number", "1")]);
    if let Some(t) = &spec.text {
        if let Some(s) = t.syllabic {
            x.leaf("syllabic", &[], s.as_str());
        }
        x.leaf("text", &[("xml:lang", t.lang)], &t.text);
    }
    match spec.extend {
        Some(Extend::Start) => x.empty("extend", &[("type", "start")]),
        Some(Extend::Continue) => x.empty("extend", &[("type", "continue")]),
        Some(Extend::Stop) => x.empty("extend", &[("type", "stop")]),
        None => {}
    }
    x.close("lyric");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::MemorySink;
    use crate::export::testutil::sample_score;
    use crate::export::{AlignedNote, NoteLyric, ScoreWarningCode};
    use crate::melody::{TempoChange, TimeSignatureChange};
    use serde_json::json;

    fn lyric(kind: SegmentKind, reading: &str, syllabic: Option<Syllabic>) -> NoteLyric {
        NoteLyric {
            surface: String::new(),
            reading: reading.to_string(),
            kind,
            syllabic,
            lang: Language::Ja,
        }
    }

    fn normal(reading: &str) -> NoteLyric {
        lyric(SegmentKind::Normal, reading, Some(Syllabic::Single))
    }

    fn hold() -> NoteLyric {
        lyric(SegmentKind::Hold, "", None)
    }

    fn note(tick: u64, dur: u64, pitch: u8, lyric: Option<NoteLyric>) -> AlignedNote {
        AlignedNote {
            phrase: 0,
            idx: 0,
            bar: 1,
            tick,
            dur,
            pitch,
            lyric,
        }
    }

    fn score_of(notes: Vec<AlignedNote>) -> AlignedScore {
        AlignedScore {
            language: Language::Ja,
            ppq: 480,
            tempo: vec![],
            time_signatures: vec![],
            notes,
            warnings: vec![],
        }
    }

    fn tweak(mut s: AlignedScore, f: impl FnOnce(&mut AlignedScore)) -> AlignedScore {
        f(&mut s);
        s
    }

    fn sigs(v: &[(u64, u8, u16)]) -> Vec<TimeSignatureChange> {
        v.iter()
            .map(|&(tick, num, den)| TimeSignatureChange { tick, num, den })
            .collect()
    }

    fn run(score: &AlignedScore, opts: &Value) -> Result<(String, ExportReport), ExportError> {
        let mut sink = MemorySink::default();
        let report = MusicXmlExporter.export(score, opts, &mut sink)?;
        assert_eq!(sink.files[0].0, "musicxml");
        Ok((
            String::from_utf8(sink.files[0].1.clone()).expect("UTF-8"),
            report,
        ))
    }

    fn xml(score: &AlignedScore, opts: &Value) -> String {
        run(score, opts).expect("書き出せること").0
    }

    type Node<'a, 'b> = roxmltree::Node<'a, 'b>;

    fn parse(s: &str) -> roxmltree::Document<'_> {
        let opts = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        roxmltree::Document::parse_with_options(s, opts).expect("整形式であること")
    }

    fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
        n.children().find(|c| c.has_tag_name(name))
    }

    fn count_children(n: Node<'_, '_>, name: &str) -> usize {
        n.children().filter(|c| c.has_tag_name(name)).count()
    }

    fn text_of(n: Node<'_, '_>, name: &str) -> String {
        child(n, name)
            .and_then(|c| c.text())
            .unwrap_or_default()
            .to_string()
    }

    fn measures<'a, 'b>(doc: &'b roxmltree::Document<'a>) -> Vec<Node<'a, 'b>> {
        doc.descendants()
            .filter(|n| n.has_tag_name("measure"))
            .collect()
    }

    fn notes_of<'a, 'b>(m: Node<'a, 'b>) -> Vec<Node<'a, 'b>> {
        m.children().filter(|n| n.has_tag_name("note")).collect()
    }

    fn duration_sum(m: Node<'_, '_>) -> u64 {
        notes_of(m)
            .iter()
            .map(|n| text_of(*n, "duration").parse::<u64>().expect("数値"))
            .sum()
    }

    /// 音符の順に、歌詞の text（歌詞の無い音符は None、text の無い歌詞は空）。
    fn lyric_texts(doc: &roxmltree::Document<'_>) -> Vec<Option<String>> {
        doc.descendants()
            .filter(|n| n.has_tag_name("note"))
            .map(|n| child(n, "lyric").map(|l| text_of(l, "text")))
            .collect()
    }

    fn extends(doc: &roxmltree::Document<'_>) -> Vec<Option<String>> {
        doc.descendants()
            .filter(|n| n.has_tag_name("note"))
            .map(|n| {
                child(n, "lyric")
                    .and_then(|l| child(l, "extend"))
                    .and_then(|e| e.attribute("type").map(str::to_string))
            })
            .collect()
    }

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn output_matches_snapshot() {
        insta::assert_snapshot!(xml(&sample_score(), &Value::Null));
    }

    #[test]
    fn info_describes_the_format() {
        let info = MusicXmlExporter.info();
        assert_eq!(info.id, "musicxml");
        assert_eq!(info.extensions, vec!["musicxml"]);
        assert_eq!(info.status, ExportStatus::Experimental);
        for key in ["hold", "japanese", "unsung_notes"] {
            assert!(info.options["properties"][key].is_object(), "{key}");
        }
    }

    #[test]
    fn document_is_well_formed_with_expected_skeleton() {
        let s = xml(&sample_score(), &Value::Null);
        assert!(
            s.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE score-partwise")
        );
        let doc = parse(&s);
        let root = doc.root_element();
        assert_eq!(root.tag_name().name(), "score-partwise");
        assert_eq!(root.attribute("version"), Some("4.0"));
        let ms = measures(&doc);
        assert_eq!(ms.len(), 2);
        let attrs = child(ms[0], "attributes").expect("最初の小節に attributes");
        assert_eq!(text_of(attrs, "divisions"), "480");
        assert!(child(attrs, "key").is_some() && child(attrs, "clef").is_some());
        assert!(child(ms[1], "attributes").is_none());
    }

    #[test]
    fn note_children_follow_schema_order() {
        const ORDER: [&str; 9] = [
            "pitch",
            "rest",
            "duration",
            "tie",
            "voice",
            "type",
            "dot",
            "notations",
            "lyric",
        ];
        let rank = |name: &str| ORDER.iter().position(|o| *o == name).expect("既知の要素");
        let mut first = normal("ア");
        first.syllabic = Some(Syllabic::Begin);
        let s = xml(
            &score_of(vec![
                note(0, 1440, 61, Some(first)),
                note(1440, 960, 62, Some(hold())),
                note(2400, 160, 63, None),
            ]),
            &Value::Null,
        );
        let doc = parse(&s);
        let mut seen_tie = false;
        for n in doc.descendants().filter(|n| n.has_tag_name("note")) {
            let ranks: Vec<usize> = n
                .children()
                .filter(|c| c.is_element())
                .map(|c| rank(c.tag_name().name()))
                .collect();
            assert!(ranks.windows(2).all(|w| w[0] <= w[1]), "{s}");
            seen_tie |= child(n, "tie").is_some() && child(n, "notations").is_some();
        }
        assert!(seen_tie);
    }

    fn attr_types(n: Node<'_, '_>, tag: &str) -> Vec<String> {
        n.descendants()
            .filter(|c| c.has_tag_name(tag))
            .filter_map(|c| c.attribute("type").map(str::to_string))
            .collect()
    }

    #[test]
    fn note_crossing_a_barline_is_tied_and_keeps_lyric_on_first_piece() {
        let s = xml(
            &score_of(vec![
                note(0, 1440, 60, Some(normal("ア"))),
                note(1440, 960, 62, Some(normal("イ"))),
            ]),
            &Value::Null,
        );
        let doc = parse(&s);
        let ms = measures(&doc);
        assert_eq!(ms.len(), 2);
        let last = *notes_of(ms[0]).last().expect("音符");
        let after = notes_of(ms[1])[0];
        assert_eq!(text_of(last, "duration"), "480");
        assert_eq!(attr_types(last, "tie"), ["start"]);
        assert_eq!(attr_types(last, "tied"), ["start"]);
        assert!(child(last, "lyric").is_some());
        assert_eq!(attr_types(after, "tie"), ["stop"]);
        assert_eq!(attr_types(after, "tied"), ["stop"]);
        assert!(child(after, "lyric").is_none());
        assert_eq!(text_of(after, "duration"), "480");
        assert_eq!(duration_sum(ms[1]), 1920);
    }

    #[test]
    fn note_spanning_three_bars_has_stop_and_start_in_the_middle() {
        let s = xml(
            &score_of(vec![note(0, 1920 * 2 + 480, 60, Some(normal("ア")))]),
            &Value::Null,
        );
        let doc = parse(&s);
        let ms = measures(&doc);
        assert_eq!(ms.len(), 3);
        let mid = notes_of(ms[1])[0];
        assert_eq!(attr_types(mid, "tie"), ["stop", "start"]);
        assert_eq!(attr_types(mid, "tied"), ["stop", "start"]);
        assert_eq!(lyric_texts(&doc).iter().flatten().count(), 1);
    }

    fn expect_bars(s: &AlignedScore, expected: &[(u32, u64)]) {
        let out = xml(s, &Value::Null);
        let doc = parse(&out);
        let got: Vec<(u32, u64)> = measures(&doc)
            .iter()
            .map(|m| {
                let number = m.attribute("number").and_then(|n| n.parse().ok());
                (number.expect("番号"), duration_sum(*m))
            })
            .collect();
        assert_eq!(got, expected, "{out}");
    }

    #[test]
    fn bars_follow_three_four_and_six_eight() {
        let base = score_of(vec![note(0, 480, 60, None), note(2000, 480, 60, None)]);
        let three_four = tweak(base.clone(), |s| s.time_signatures = sigs(&[(0, 3, 4)]));
        expect_bars(&three_four, &[(1, 1440), (2, 1440)]);
        let six_eight = tweak(base, |s| s.time_signatures = sigs(&[(0, 6, 8)]));
        expect_bars(&six_eight, &[(1, 1440), (2, 1440)]);
        let out = xml(&six_eight, &Value::Null);
        assert!(out.contains("<beats>6</beats>") && out.contains("<beat-type>8</beat-type>"));
    }

    #[test]
    fn meter_change_on_a_barline_writes_new_time_once() {
        let s = tweak(
            score_of(vec![note(0, 480, 60, None), note(3000, 480, 60, None)]),
            |s| s.time_signatures = sigs(&[(0, 4, 4), (1920, 3, 4)]),
        );
        expect_bars(&s, &[(1, 1920), (2, 1440), (3, 1440)]);
        let out = xml(&s, &Value::Null);
        assert_eq!(out.matches("<time>").count(), 2);
        assert_eq!(out.matches("<divisions>").count(), 1);
    }

    #[test]
    fn meter_change_inside_a_bar_makes_a_short_bar() {
        let s = tweak(
            score_of(vec![note(0, 480, 60, None), note(3000, 480, 60, None)]),
            |s| s.time_signatures = sigs(&[(0, 4, 4), (2400, 3, 4)]),
        );
        expect_bars(&s, &[(1, 1920), (2, 480), (3, 1440)]);
    }

    #[test]
    fn bar_numbers_do_not_follow_snapped_note_bars() {
        let mut n = note(1900, 480, 60, None);
        n.bar = 2;
        expect_bars(&score_of(vec![n]), &[(1, 1920), (2, 1920)]);
    }

    #[test]
    fn malformed_scores_are_errors_not_panics() {
        let ok = || score_of(vec![note(0, 480, 60, None), note(480, 480, 62, None)]);
        let cases = vec![
            ("空", score_of(vec![])),
            ("ppq 0", tweak(ok(), |s| s.ppq = 0)),
            (
                "重なり",
                score_of(vec![note(0, 480, 60, None), note(240, 480, 62, None)]),
            ),
            (
                "逆順",
                score_of(vec![note(480, 480, 60, None), note(0, 480, 62, None)]),
            ),
            ("長さ 0", score_of(vec![note(0, 0, 60, None)])),
            ("音高", score_of(vec![note(0, 480, 200, None)])),
            ("あふれ", score_of(vec![note(u64::MAX - 1, 480, 60, None)])),
            (
                "整数 tick にならない拍子",
                tweak(ok(), |s| s.time_signatures = sigs(&[(0, 1, 256)])),
            ),
            (
                "テンポ",
                tweak(ok(), |s| {
                    s.tempo = vec![TempoChange {
                        tick: 0,
                        bpm: f64::NAN,
                    }]
                }),
            ),
            (
                "拍子の逆順",
                tweak(ok(), |s| {
                    s.time_signatures = sigs(&[(0, 4, 4), (960, 3, 4), (480, 2, 4)])
                }),
            ),
            (
                "遠い音符",
                score_of(vec![note(480 * 4 * 100_000, 480, 60, None)]),
            ),
            (
                "divisions",
                tweak(score_of(vec![note(1, 480, 60, None)]), |s| s.ppq = 20_000),
            ),
        ];
        for (name, s) in cases {
            let err = run(&s, &Value::Null).expect_err(name);
            assert!(matches!(err, ExportError::Unsupported(_)), "{name}: {err}");
        }
    }

    #[test]
    fn large_ppq_is_reduced_by_the_common_divisor() {
        let s = tweak(
            score_of(vec![
                note(0, 15_000, 60, None),
                note(30_000, 30_000, 62, None),
            ]),
            |s| s.ppq = 30_000,
        );
        let out = xml(&s, &Value::Null);
        let doc = parse(&out);
        let ms = measures(&doc);
        let attrs = child(ms[0], "attributes").expect("attributes");
        assert_eq!(text_of(attrs, "divisions"), "2");
        assert_eq!(duration_sum(ms[0]), 8);
    }

    #[test]
    fn hold_styles() {
        let s = score_of(vec![
            note(0, 480, 60, Some(normal("ア"))),
            note(480, 480, 60, Some(hold())),
            note(960, 480, 60, Some(hold())),
            note(1440, 480, 60, Some(normal("イ"))),
        ]);

        let extend = xml(&s, &json!({"hold": "extend"}));
        assert_eq!(xml(&s, &Value::Null), extend, "既定は extend");
        let doc = parse(&extend);
        assert_eq!(
            lyric_texts(&doc),
            [some("あ"), some(""), some(""), some("い")]
        );
        assert_eq!(
            extends(&doc),
            [some("start"), some("continue"), some("stop"), None]
        );

        let dash = xml(&s, &json!({"hold": "dash"}));
        let doc = parse(&dash);
        assert_eq!(
            lyric_texts(&doc),
            [some("あ"), some("-"), some("-"), some("い")]
        );
        assert!(extends(&doc).iter().all(Option::is_none));

        let long_vowel = xml(&s, &json!({"hold": "long_vowel"}));
        assert_eq!(
            lyric_texts(&parse(&long_vowel)),
            [some("あ"), some("ー"), some("ー"), some("い")]
        );
    }

    #[test]
    fn long_vowel_hold_in_english_is_a_hyphen() {
        let mut a = normal("a");
        a.lang = Language::En;
        let mut h = hold();
        h.lang = Language::En;
        let s = score_of(vec![note(0, 480, 60, Some(a)), note(480, 480, 60, Some(h))]);
        let out = xml(&s, &json!({"hold": "long_vowel"}));
        assert_eq!(lyric_texts(&parse(&out))[1], some("-"));
    }

    /// 伸ばしの音符の、歌詞の表記と `xml:lang`。
    fn hold_text_and_lang(s: &AlignedScore, idx: usize) -> (String, String) {
        let out = xml(s, &json!({"hold": "long_vowel"}));
        let doc = parse(&out);
        let text = doc
            .descendants()
            .filter(|n| n.has_tag_name("note"))
            .nth(idx)
            .and_then(|n| n.descendants().find(|c| c.has_tag_name("text")))
            .expect("伸ばしの歌詞があること");
        let lang = text
            .attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
            .unwrap_or_default();
        (
            text.text().unwrap_or_default().to_string(),
            lang.to_string(),
        )
    }

    #[test]
    fn hold_follows_the_language_of_the_sung_word_in_mixed_lines() {
        // 日本語の行の英語の語を伸ばす。伸ばしの lang は行の言語（ja）
        let mut heart = normal("Heart");
        heart.lang = Language::En;
        let s = score_of(vec![
            note(0, 480, 60, Some(heart)),
            note(480, 480, 60, Some(hold())),
        ]);
        assert_eq!(hold_text_and_lang(&s, 1), ("-".into(), "en".into()));

        // 英語の行の日本語の語を伸ばす
        let mut h = hold();
        h.lang = Language::En;
        let s = score_of(vec![
            note(0, 480, 60, Some(normal("ア"))),
            note(480, 480, 60, Some(h)),
        ]);
        assert_eq!(hold_text_and_lang(&s, 1), ("ー".into(), "ja".into()));
    }

    #[test]
    fn hold_without_a_preceding_lyric_has_no_lyric_in_extend_mode() {
        let s = score_of(vec![note(0, 480, 60, Some(hold()))]);
        assert_eq!(lyric_texts(&parse(&xml(&s, &Value::Null)))[0], None);
    }

    #[test]
    fn unsung_notes_become_rests_or_lyricless_notes() {
        let s = score_of(vec![
            note(0, 480, 60, Some(normal("ア"))),
            note(480, 480, 62, Some(lyric(SegmentKind::Rest, "", None))),
            note(960, 480, 64, None),
        ]);
        let rest = xml(&s, &json!({"unsung_notes": "rest"}));
        assert_eq!(xml(&s, &Value::Null), rest, "既定は rest");
        let doc = parse(&rest);
        let ns = notes_of(measures(&doc)[0]);
        assert!(child(ns[1], "rest").is_some());
        assert_eq!(rest.matches("<pitch>").count(), 2);

        let kept = xml(&s, &json!({"unsung_notes": "note"}));
        assert_eq!(kept.matches("<pitch>").count(), 3);
        assert_eq!(kept.matches("<lyric").count(), 1);
    }

    #[test]
    fn japanese_scripts() {
        let s = score_of(vec![
            note(0, 480, 60, Some(normal("コ"))),
            note(480, 480, 60, Some(normal("ー"))),
            note(960, 480, 60, Some(normal("ヲ"))),
            note(1440, 480, 60, Some(normal("アメ"))),
        ]);
        let texts = |opts: Value| -> Vec<Option<String>> { lyric_texts(&parse(&xml(&s, &opts))) };
        assert_eq!(
            texts(json!({})),
            [some("こ"), some("ー"), some("を"), some("あめ")]
        );
        assert_eq!(
            texts(json!({"japanese": "katakana"})),
            [some("コ"), some("ー"), some("ヲ"), some("アメ")]
        );
        assert_eq!(
            texts(json!({"japanese": "romaji"})),
            [some("ko"), some("o"), some("o"), some("ame")]
        );
    }

    #[test]
    fn lyric_language_and_syllabic_are_written() {
        let mut l = lyric(SegmentKind::Normal, "Twin", Some(Syllabic::Begin));
        l.lang = Language::En;
        let out = xml(&score_of(vec![note(0, 480, 60, Some(l))]), &Value::Null);
        assert!(out.contains("<syllabic>begin</syllabic>"));
        assert!(out.contains("<text xml:lang=\"en\">Twin</text>"));
        let doc = parse(&out);
        let t = doc
            .descendants()
            .find(|n| n.has_tag_name("text"))
            .expect("text");
        assert_eq!(
            t.attribute(("http://www.w3.org/XML/1998/namespace", "lang")),
            Some("en")
        );
    }

    #[test]
    fn empty_english_fragments_are_treated_as_holds_and_reported() {
        let en = |reading: &str, surface: &str, syl| NoteLyric {
            surface: surface.to_string(),
            reading: reading.to_string(),
            kind: SegmentKind::Normal,
            syllabic: Some(syl),
            lang: Language::En,
        };
        let s = score_of(vec![
            note(0, 480, 60, Some(en("Wh", "Why", Syllabic::Begin))),
            note(480, 480, 60, Some(en("", "", Syllabic::End))),
        ]);
        let (out, report) = run(&s, &Value::Null).expect("書き出せること");
        let doc = parse(&out);
        // 語が閉じ、延長線でつながる
        assert!(out.contains("<syllabic>single</syllabic>"), "{out}");
        assert_eq!(extends(&doc)[..2], [some("start"), some("stop")]);
        let w = report.warnings.last().expect("警告");
        assert_eq!(w.code, ScoreWarningCode::FormatOmitsInfo);
        assert!(w.message.contains("綴りが空の音節（Why）"), "{}", w.message);
    }

    #[test]
    fn omitted_info_lists_only_what_is_present() {
        let (_, report) = run(&sample_score(), &Value::Null).expect("書き出せること");
        let w = report.warnings.last().expect("警告");
        assert_eq!(w.code, ScoreWarningCode::FormatOmitsInfo);
        assert!(w.message.contains("表記、フレーズ番号"), "{}", w.message);

        let s = score_of(vec![note(0, 480, 60, Some(normal("ア")))]);
        let (_, report) = run(&s, &Value::Null).expect("書き出せること");
        let w = report.warnings.last().expect("警告");
        assert!(!w.message.contains("表記"), "{}", w.message);
        assert!(w.message.contains("フレーズ番号"), "{}", w.message);
    }

    #[test]
    fn type_and_dots_only_when_exactly_representable() {
        let s = score_of(vec![
            note(0, 720, 60, None),
            note(720, 160, 60, None),
            note(880, 560, 60, None),
            note(1440, 480, 60, None),
        ]);
        let out = xml(&s, &Value::Null);
        let doc = parse(&out);
        let ns = notes_of(measures(&doc)[0]);
        assert_eq!(text_of(ns[0], "type"), "quarter");
        assert_eq!(count_children(ns[0], "dot"), 1);
        // 3 連符の長さ（480 / 3）や、付点で表せない長さは type を省く
        assert!(child(ns[1], "type").is_none());
        assert_eq!(text_of(ns[1], "duration"), "160");
        assert!(child(ns[2], "type").is_none());
        assert_eq!(text_of(ns[3], "type"), "quarter");
        assert_eq!(count_children(ns[3], "dot"), 0);
    }

    #[test]
    fn up_to_three_dots_are_written() {
        for (dur, name, dots) in [(840, "quarter", 2), (900, "quarter", 3), (1800, "half", 3)] {
            let out = xml(&score_of(vec![note(0, dur, 60, None)]), &Value::Null);
            let doc = parse(&out);
            let n = notes_of(measures(&doc)[0])[0];
            assert_eq!(text_of(n, "type"), name, "{dur}");
            assert_eq!(count_children(n, "dot"), dots, "{dur}");
        }
        // 付点 4 個は表せない（1.9375 拍）
        let out = xml(
            &score_of(vec![note(0, 930, 60, None)]),
            &json!({ "snap_quarters": 0 }),
        );
        let doc = parse(&out);
        assert!(child(notes_of(measures(&doc)[0])[0], "type").is_none());
    }

    #[test]
    fn empty_measures_are_whole_measure_rests() {
        let s = score_of(vec![note(0, 480, 60, None), note(1920 * 2, 480, 60, None)]);
        let out = xml(&s, &Value::Null);
        let doc = parse(&out);
        let ms = measures(&doc);
        assert_eq!(ms.len(), 3);
        let ns = notes_of(ms[1]);
        assert_eq!(ns.len(), 1);
        let rest = child(ns[0], "rest").expect("休符");
        assert_eq!(rest.attribute("measure"), Some("yes"));
        assert_eq!(text_of(ns[0], "duration"), "1920");
        assert!(child(ns[0], "type").is_none());
        // 余りのある小節の休符は measure 属性を持たない
        let first = notes_of(ms[0]);
        let rest = child(first[1], "rest").expect("休符");
        assert!(rest.attribute("measure").is_none());
        assert_eq!(text_of(first[1], "duration"), "1440");
    }

    #[test]
    fn pitch_spelling_uses_sharps_and_c4_is_60() {
        let s = score_of(vec![
            note(0, 480, 60, None),
            note(480, 480, 61, None),
            note(960, 480, 71, None),
            note(1440, 480, 72, None),
        ]);
        let out = xml(&s, &Value::Null);
        let doc = parse(&out);
        let got: Vec<String> = doc
            .descendants()
            .filter(|n| n.has_tag_name("pitch"))
            .map(|p| {
                let sharp = if child(p, "alter").is_some() { "#" } else { "" };
                format!("{}{sharp}{}", text_of(p, "step"), text_of(p, "octave"))
            })
            .collect();
        assert_eq!(got, ["C4", "C#4", "B4", "C5"]);
    }

    #[test]
    fn tempo_changes_become_directions_before_the_item() {
        let s = tweak(
            score_of(vec![
                note(0, 960, 60, None),
                note(960, 960, 62, None),
                note(1920, 480, 64, None),
            ]),
            |s| {
                s.tempo = vec![
                    TempoChange {
                        tick: 0,
                        bpm: 120.0,
                    },
                    TempoChange {
                        tick: 960,
                        bpm: 90.5,
                    },
                    TempoChange {
                        tick: 1200,
                        bpm: 100.123,
                    },
                    TempoChange {
                        tick: 1920,
                        bpm: 60.0,
                    },
                    TempoChange {
                        tick: 99_999,
                        bpm: 70.0,
                    },
                ]
            },
        );
        let out = xml(&s, &Value::Null);
        let doc = parse(&out);
        let got: Vec<(String, Option<String>, String)> = doc
            .descendants()
            .filter(|n| n.has_tag_name("direction"))
            .map(|d| {
                let metronome = child(child(d, "direction-type").expect("type"), "metronome");
                (
                    text_of(metronome.expect("metronome"), "per-minute"),
                    child(d, "offset")
                        .and_then(|o| o.text())
                        .map(str::to_string),
                    child(d, "sound")
                        .and_then(|s| s.attribute("tempo"))
                        .unwrap_or_default()
                        .to_string(),
                )
            })
            .collect();
        let t = |bpm: &str, offset: Option<&str>| {
            (bpm.to_string(), offset.map(str::to_string), bpm.to_string())
        };
        assert_eq!(
            got,
            [
                t("120", None),
                t("90.5", None),
                t("100.12", Some("240")),
                t("60", None)
            ]
        );
        let ms = measures(&doc);
        let order: Vec<&str> = ms[0]
            .children()
            .filter(|c| c.is_element())
            .map(|c| c.tag_name().name())
            .collect();
        assert_eq!(
            order,
            [
                "attributes",
                "direction",
                "note",
                "direction",
                "direction",
                "note"
            ]
        );
        assert_eq!(
            child(ms[1], "direction").map(|d| d.attribute("placement")),
            Some(Some("above"))
        );
    }

    #[test]
    fn unknown_options_are_rejected() {
        for opts in [json!({"bogus": 1}), json!({"hold": "bogus"})] {
            let err = run(&sample_score(), &opts).expect_err("拒否されること");
            assert!(matches!(err, ExportError::InvalidOptions(_)));
        }
    }

    #[test]
    fn special_characters_are_escaped() {
        let mut l = lyric(SegmentKind::Normal, "a&b<c>\"d'", Some(Syllabic::Single));
        l.lang = Language::En;
        let out = xml(&score_of(vec![note(0, 480, 60, Some(l))]), &Value::Null);
        assert!(out.contains("a&amp;b&lt;c&gt;&quot;d&apos;"), "{out}");
        let doc = parse(&out);
        let t = doc
            .descendants()
            .find(|n| n.has_tag_name("text"))
            .expect("text");
        assert_eq!(t.text(), Some("a&b<c>\"d'"));
    }

    #[test]
    fn output_is_deterministic() {
        let s = sample_score();
        assert_eq!(xml(&s, &Value::Null), xml(&s, &Value::Null));
    }

    fn syllabics(out: &str) -> Vec<String> {
        parse(out)
            .descendants()
            .filter(|n| n.has_tag_name("syllabic"))
            .filter_map(|n| n.text().map(str::to_string))
            .collect()
    }

    #[test]
    fn japanese_lyrics_are_always_single() {
        let mut a = normal("ヒ");
        a.syllabic = Some(Syllabic::Begin);
        let mut b = normal("ラ");
        b.syllabic = Some(Syllabic::End);
        let out = xml(
            &score_of(vec![note(0, 480, 60, Some(a)), note(480, 480, 62, Some(b))]),
            &Value::Null,
        );
        assert_eq!(syllabics(&out), ["single", "single"]);
    }

    #[test]
    fn english_word_keeps_begin_and_end() {
        let en = |reading: &str, syl| NoteLyric {
            surface: reading.to_string(),
            reading: reading.to_string(),
            kind: SegmentKind::Normal,
            syllabic: Some(syl),
            lang: Language::En,
        };
        let out = xml(
            &score_of(vec![
                note(0, 480, 60, Some(en("Twin", Syllabic::Begin))),
                note(480, 480, 62, Some(en("kle", Syllabic::End))),
            ]),
            &Value::Null,
        );
        assert_eq!(syllabics(&out), ["begin", "end"]);
    }

    fn off_grid_score() -> AlignedScore {
        score_of(vec![
            note(0, 1919, 60, Some(normal("ア"))),
            note(1919, 481, 62, Some(normal("イ"))),
        ])
    }

    fn note_durations(out: &str) -> Vec<String> {
        parse(out)
            .descendants()
            .filter(|n| n.has_tag_name("note"))
            .map(|n| text_of(n, "duration"))
            .collect()
    }

    #[test]
    fn note_one_tick_before_barline_is_written_on_the_barline() {
        let out = xml(&off_grid_score(), &Value::Null);
        // 1 tick の片や 361 tick の端数が出ない
        assert_eq!(note_durations(&out), ["1920", "480", "1440"]);
        assert!(!out.contains("<duration>1</duration>"), "{out}");
    }

    #[test]
    fn zero_snap_quarters_keeps_the_original_ticks() {
        let out = xml(&off_grid_score(), &json!({ "snap_quarters": 0 }));
        assert!(
            out.contains("<duration>1919</duration>") || out.contains("<duration>1</duration>")
        );
        assert_ne!(out, xml(&off_grid_score(), &Value::Null));
    }

    #[test]
    fn measures_keep_their_length_after_snapping() {
        let out = xml(&off_grid_score(), &Value::Null);
        let doc = parse(&out);
        let ms = measures(&doc);
        assert_eq!(ms.len(), 2);
        for m in ms {
            assert_eq!(duration_sum(m), 1920);
        }
    }

    #[test]
    fn invalid_snap_quarters_is_an_error() {
        for v in [
            json!({ "snap_quarters": -1 }),
            json!({ "snap_quarters": "a" }),
        ] {
            assert!(matches!(
                run(&off_grid_score(), &v),
                Err(ExportError::InvalidOptions(_))
            ));
        }
    }

    #[test]
    fn snap_quarters_is_in_the_options_schema() {
        let info = MusicXmlExporter.info();
        assert!(info.options.to_string().contains("snap_quarters"));
    }
}
