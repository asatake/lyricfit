# 設計書: 曲先作詞支援 MCP サーバー（仮称 lyricfit）

作成日: 2026-12-09 / 状態: 構想から設計の段階（実装前）

## 1. 背景と目的

AI に曲先（メロディ先行）で歌詞を書かせるのは難しい。LLM は次の点が苦手で、これが品質の大半を決める。

- モーラ数、音節数を正確に数えること
- 音符のリズム、強拍、長音符の位置に語を合わせること
- 日本語のピッチアクセントとメロディの上下の整合

そこで、LLM には「意味のある歌詞を書く」ことだけを任せ、数えて検証する部分を決定論的なツール（この MCP サーバー）に切り出す。専用モデルは作らない。理由は、メロディと歌詞が対応したデータが乏しく、著作権の面でも集めにくいため。

### 想定する使い方

1. ユーザーが DAW でメロディ（ボーカルトラック）を作り、SMF で書き出す。
2. LLM が `analyze_melody` でフレーズごとの制約を得る。
3. ストーリー、暗に入れたいメッセージ、入れたいフレーズの指示を受けて歌詞の候補を書く。
4. `check_lyrics` で検証し、違反箇所を受け取って書き直す（数回繰り返す）。
5. 良い候補を `export_alignment` で書き出す。

ストーリーやメッセージの取り込みは LLM 側（skill のプロンプト）の役割。このサーバーは「必須フレーズ」の検証だけを手伝う（4.2 参照）。

### 対象ユーザー

- 当面は作者本人（エンジニアでもある DTM ユーザー）。
- 将来は DAW 中心のユーザーにも配布したい。ターミナルを使わなくても導入できる形（ワンクリックで入る拡張機能の形式など）を、後のフェーズで検討する。

## 2. 全体構成

```
[DAW] --SMF--> analyze_melody ---> Melody(JSON)
                                      |
 LLM(歌詞案) --lyrics--> check_lyrics + 整列(DP) ---> 違反リスト + 割り当て
                                      |
                      export_alignment --> 出力形式レジストリ(Exporter) --> 各形式
                                           (json / csv / text / 後から MusicXML, SMF歌詞, UST など)
```

- `lyricfit-core`: すべてのロジック。LLM にも MCP にも依存しない純粋なライブラリ。
- `lyricfit-mcp`: core を MCP ツールとして公開する薄い層。stdio で動く。
- ローカルで完結する。ネットワークには出ない。

## 3. データ形式

### 3.1 Melody（analyze_melody の出力）

```json
{
  "ppq": 480,
  "track": { "index": 1, "name": "Vocal" },
  "tempo": [{ "tick": 0, "bpm": 120.0 }],
  "time_signatures": [{ "tick": 0, "num": 4, "den": 4 }],
  "phrases": [
    {
      "id": 0,
      "bar": 1,
      "start_tick": 0,
      "end_tick": 1920,
      "notes": [
        { "idx": 0, "tick": 0, "dur": 240, "pitch": 67, "bar": 1,
          "beat": "strong", "syncopated": false, "long": false, "high": false,
          "melisma_candidate": false, "two_mora": true }
      ],
      "groups": [2, 2, 4],
      "capacity": { "min": 6, "typical": 8, "max": 11 }
    }
  ],
  "warnings": [
    { "code": "OVERLAP_TRUNCATED", "message": "...", "tick": null }
  ]
}
```

- 時間は tick（SMF の PPQ 基準の絶対位置）。テンポと拍子は全トラックから集める。無ければ SMF の既定（120 BPM、4/4）を tick 0 に補う。
- `idx`: 曲全体での音符の通し番号。フレーズ分割の設定を変えても、整列や違反の位置指定で音符を一意に指せるようにするため。`bar` は 1 始まりの小節番号。
- `beat`: 拍子記号から求めた強弱（strong / medium / weak）。既定は、単純拍子は 1 拍目が strong、4 拍子の 3 拍目が medium、他は weak。複合拍子（6/8、12/8 など）は 3 つの単位を 1 拍にまとめ、2 拍なら [strong, medium]、3 拍なら [strong, weak, weak]、4 拍なら [strong, weak, medium, weak] を拍頭に付ける（それ以外の拍数は 1 拍目だけ strong）。拍頭からずれた音符（裏拍）は weak。拍子ごとのパターンは設定で上書きできる。
- 食い（拍の少し前に鳴り始め、strong / medium の拍をまたいで伸びる音）は、またいだ拍の強さを `beat` にし、`syncopated: true` を付ける。食いとみなすのは、その拍の前、一定の幅（既定は 8 分音符）以内に鳴り始めた音。J-POP に多い食いの音を弱拍とみなすと、強拍に乗った助詞を見逃すため。`bar` は鳴り始めの小節のまま。
- 演奏の揺れを吸収するため、小節と拍の判定では、拍の位置から吸着幅（既定は 64 分音符）以内の音符をその拍にあるとみなす。出力の `tick` は元のまま。
- `long`: 長音符かどうか（既定は 4 分音符以上）。`high`: フレーズの最高音から一定の半音数（既定 2）以内の音。フレーズの音域がそれ以下なら付けない。
- `two_mora`: 長さが「最小のモーラ長（既定は 16 分音符）」の 2 倍以上で、2 モーラまで載せられる音符。`melisma_candidate`: 前のモーラを伸ばして歌っても自然な音符（下の `min` の候補の条件）。capacity と整列（5.2）は、この 2 つの印で同じ判定を使う。
- `groups`: フレーズの音符を、短い休符で区切ったまとまりごとの音符数（例: `[2, 2, 5, 3, 5]`）。合計は `notes` の数と一致する。区切りは `phrase.group_rest_quarters`（既定は 16 分音符）以上の休符で（拍の吸着幅 `beat_tolerance_quarters` だけ短くてもよい。DAW の MIDI の 1 tick のずれで区切りを落とさないため）、フレーズを分ける休符（3.2）より短いものを拾う。歌詞の語をまとまりごとに置く目安で、モーラ数の数え直しを歌詞側に任せないために持つ。古い Melody JSON のように省略されたときは空配列として読む。
- `capacity`: そのフレーズに入るモーラ数の目安。係数は仮置きで、整列の評価（8 章）で調整する。
  - `typical`: 音符数。
  - `max`: 音符ごとに、長さが「最小のモーラ長（既定は 16 分音符）」の 2 倍以上なら 2、それ以外は 1 として足したもの。整列の詰め込みと分割が 1 音符 2 モーラまでなのに合わせる。
  - `min`: `typical` から、メリスマの候補を引いたもの。候補は、フレーズの先頭以外で、強拍でなく、短く（既定は 8 分音符以下）、直前の音との音程が小さい（既定は 2 半音以下）音符。
- トラックの選び方（4.1）、単旋律への落とし方、警告の扱い:
  - 同時に始まる音符（既定の許容は 128 分音符）は、最高音または最低音を取る（設定）。
  - 前の音符が鳴っている間に次の音符が始まったときは、前の音符を次の開始で切る（既定。レガート向け）か、同時に始まる場合と同じ規則で勝つ方を残す（2 声が混ざったトラック向け）かを選べる。
  - ごく短い音符（既定は 64 分音符未満）は捨てる。
  - 不正なテンポ（0）と拍子（分子 0、分母 128 以上）は無視する。
  - こうした処理をしたときは `warnings` に理由コード（`MULTIPLE_NOTE_TRACKS`、`UNCLOSED_NOTE`、`SHORT_NOTE_DROPPED`、`POLYPHONY_REDUCED`、`OVERLAP_TRUNCATED`、`OVERLAP_NOTE_DROPPED`、`INVALID_TIME_SIGNATURE`、`INVALID_TEMPO`）と件数を残す。
- SMPTE タイミングの SMF と、format 2（各トラックが別の曲）の SMF には対応しない（エラーを返す）。

### 3.2 フレーズ分割

- 休符が設定値（既定は 4 分音符相当）以上続く位置で区切る。
- 休符で区切ったフレーズが、最大小節数（既定は 4 小節）を超えて続くときは、小節線で分割する。開始小節から最大小節数だけ進んだ小節以降で、最初に始まる音符から新しいフレーズにする。
- 区切りの閾値は引数で変えられるようにする。
- フレーズの中は、`phrase.group_rest_quarters`（既定は 16 分音符相当、0 より大きい値。拍の吸着幅だけ短くてもよい）以上の休符で音符のまとまりに分け、その音符数を `groups`（3.1）に入れる。

### 3.3 AlignedScore（整列結果の中間表現）

出力形式ごとの処理を、整列のロジックから切り離すために、整列の結果は形式に依存しない中間表現にまとめる。Exporter（4.5）は、これだけを入力とする。

```json
{
  "language": "ja",
  "ppq": 480,
  "tempo": [{ "tick": 0, "bpm": 120.0 }],
  "time_signatures": [{ "tick": 0, "num": 4, "den": 4 }],
  "notes": [
    {
      "phrase": 0, "idx": 0, "bar": 1, "tick": 0, "dur": 240, "pitch": 67,
      "lyric": {
        "surface": "空",
        "reading": "そ",
        "kind": "normal",
        "syllabic": "single",
        "lang": "ja"
      }
    }
  ],
  "warnings": []
}
```

- 実装は `lyricfit_core::export` の `AlignedScore`。`AlignedScore::from_check(&Melody, &CheckResult)` で作る。
- `notes` は旋律の全音符を曲の順に並べる。行のあるフレーズは整列の区切り（`segments`）ごとに 1 つで、分割した音符は同じ `idx` の 2 つになる（`tick`、`dur` は区切りのもの、`bar` は元の音符のもの）。行の無いフレーズの音符は `lyric: null`。行のあるフレーズでは、使わない音符も `rest` の区切りになるため、すべての音符が歌詞を持つ。
- `language` は最初の行の言語（行が無ければ `ja`）。日英混在がありうるため、正は各音符の `lyric.lang`（語の言語。`hold`、`rest` は行の言語）。
- `kind`: `normal`（新しい歌詞単位を歌う）、`hold`（前の歌詞を伸ばす。メリスマや長音）、`split_continuation`（分割した音符の後半）、`rest`。
- `surface`（表記）と `reading`（読み）の両方を持つ。形式によって、表記、かな、ローマ字のどれが必要かが違うため。
- 表層と読みの対応は形態素の単位までしか取れない（5.1）。そのため、語の最初のモーラが乗る音符に語の表層を置き、同じ語の残りの音符の `surface` は空にする。
- 英語の `reading` は、綴りを音節ごとに区切った断片（`hap`、`py`）。区切りは近似で、断片を連結すると表層に戻る（5.5）。音素（ARPAbet）と強勢は、解析結果の歌う単位（`SungUnit`）の `phonemes` と `stress` が持つ。
- `syllabic`（`single` / `begin` / `middle` / `end`）で語内の位置を示す。MusicXML などで必要になる。`normal` と `split_continuation`（後半も 1 つの単位を歌うため）に付け、他は `null`。区切りの最初の単位が語の先頭か、最後の単位が語の末尾かで決める（詰め込みで 2 語にまたがるときは、最初の単位の語の先頭と、最後の単位の語の末尾を見る）。日本語も同じ規則で、語の単位で付ける。
- `warnings`（`code`、`phrase`、`note_idx`、`message`）: 詰め込み・分割でリズムが変わった箇所（`RHYTHM_CHANGED_BY_PACK`、`RHYTHM_CHANGED_BY_SPLIT`）と、乗らなかったモーラ（`DROPPED_UNITS`、行ごとに 1 件）。Exporter は、これに加えて、形式が表現できない情報を、黙って捨てずに `warnings` で返す（`FORMAT_OMITS_INFO`、1 回の書き出しで 1 件まで、曲全体の警告なので `phrase` と `note_idx` は `null`）。省いた情報が入力に実際にあるときだけ挙げる。

## 4. MCP ツール

MCP サーバー（`lyricfit-mcp`）は rmcp で stdio に 4 つのツールを公開する。入出力の型は core の型をそのまま使い、スキーマは schemars で生成する。サーバーは状態を持たず、呼び出しごとに旋律を解析し直す。解析器（辞書）と Exporter のレジストリは起動時に 1 度だけ作る。

- 失敗の返し方: 利用者が直せる失敗（ファイルが無い、フレーズ番号が無い、設定が不正、既存ファイルがある）は、ツールの結果のエラー（`isError: true`、日本語のメッセージ）で返す。JSON-RPC のエラーは、クライアントで中身が見えないため使わない。
- 旋律の渡し方（check_lyrics、export_alignment で共通）: `midi_path`（と解析設定 `analyze_options`）か、analyze_melody の出力 `melody` の、どちらか 1 つ。両方、どちらも無し、`melody` と `analyze_options` の組み合わせはエラー（指定が黙って無視されないように）。通常は `midi_path` を使い、LLM が大きな JSON を書き写さずに済むようにする。
- パスは受けたまま使う（相対パスはサーバーの作業ディレクトリ基準）。MIDI ファイルは通常のファイル（FIFO やデバイスは不可）で、16 MiB まで。
- 整列する 1 フレーズの大きさには上限がある（（音符数+1）×（歌う単位数+1）が 100 万まで。整列の表がこの 4 倍の要素を使い、約 40 MB）。超えたら、整列を始める前にエラーで返す。実際のフレーズには十分な余裕がある。

### 4.1 analyze_melody

- 入力: `midi_path`、`options`（core の `AnalyzeOptions`。`track`（番号または名前）、`channel`（format 0 の SMF 向け）、フレーズ分割と単旋律化の設定。省略した項目は既定値）。
- `track` を省略したときは、音符数が最も多いトラックを使う（同数なら番号が小さい方）。音符のあるトラックが複数あれば、候補を `MULTIPLE_NOTE_TRACKS` 警告で返す。
- 出力: 3.1 の Melody。

```json
{ "midi_path": "/home/u/song/vocal.mid",
  "options": { "track": "Vocal", "phrase": { "rest_quarters": 1.0, "max_bars": 4 } } }
```

### 4.2 check_lyrics

- 入力
  - 旋律: `midi_path` + `analyze_options`、または `melody`（4 章の冒頭）。
  - `lines`: `{ "phrase": 2, "text": "...", "language": "ja" }` の配列（core の `LineInput`）。フレーズ番号を明示し、一部のフレーズだけを検証し直せるようにする。存在しないフレーズ番号と、同じフレーズの重複はエラー。
  - `language`: `ja` / `en`（行ごとの指定、省略時は `ja`）。語の言語は文字種で決め（英字は英語、かな・漢字・日本語の句読点は日本語）、空白・数字・ASCII の記号など文字種で決まらない文字は行の `language` に従う。日英混在の行も扱う（5.5）。
  - `must_include`: 必須フレーズの配列（core の `RequiredPhrase`）。`{ "text": "そら", "phrase": 3 }`。`phrase` を指定するとそのフレーズの行だけ、省略すると今回渡した行すべてから探す。照合は表記の部分一致で、空白を無視し、英字の大小を区別しない。見つからなければ `MISSING_REQUIRED_PHRASE`（5.3）。読みでの照合（「君」と「きみ」）はしない。
  - `options`: 整列の許容設定（`allow_pack`: 1 音符に複数モーラを詰める、既定 true。`allow_split`: 音符を分割する、既定 false。`stress_monosyllables`: 1 音節語の強勢も判定する、既定 false）、コスト係数の上書き（`costs`）。core は serde の構造体（`AlignOptions`）だけを持つ。
- 出力（core の `CheckResult`）
  - 行ごとの解析結果（読み、モーラ列または音節列、アクセント、強勢）。
  - 整列結果（`segments`: 歌う区切りごと。音符、または分割した音符の片方。種別は `normal` / `hold` / `split_continuation` / `rest`。乗せたモーラ、読み、表層を持ち、3.3 の AlignedScore にそのまま写せる）。乗らなかったモーラは `dropped_units`。
  - `fit`: 行ごとの内訳。`notes`（音符数）、`units`（歌う単位の数）、`held`（前の音を伸ばした音符）、`packed`（2 単位を詰めた音符。撥音・促音・長音の自然な詰め込みは数えない）、`split`（2 つに割った音符）、`unused`（歌わず休んだ音符）、`dropped`（乗らなかった単位）。1 音符 1 モーラでない行を見分けるのに使う。
  - `violations`: 違反の配列（5.3 の形式）。必須フレーズの違反は最後に足す。`total_cost` には含めない。
  - `total_cost` と項目別の内訳。

```json
{ "midi_path": "/home/u/song/vocal.mid",
  "analyze_options": { "track": "Vocal" },
  "lines": [
    { "phrase": 0, "text": "あおいそらに" },
    { "phrase": 1, "text": "Shine on me", "language": "en" } ],
  "must_include": [ { "text": "そら" }, { "text": "Shine", "phrase": 1 } ],
  "options": { "allow_pack": true, "costs": { "pack": 2.0 } } }
```

### 4.3 export_alignment

- 入力: check_lyrics と同じ旋律、`lines`、`options`（`must_include` は受けない）と、`format`（出力形式の ID。一覧は 4.4）、`format_options`（形式ごとの設定。4.4 のスキーマに従う）、`output_dir`（無ければ作る）、`file_stem`（拡張子を除いたファイル名、既定 `lyricfit`。区切り文字と `..` は不可）、`overwrite`（既定 false）。
- check_lyrics と同じ整列をし直して AlignedScore（3.3）を作り、書き出す。LLM が AlignedScore を組み立てたり書き写したりしなくて済むようにするため。
- 書き出し先は `output_dir/file_stem.拡張子`。既存のファイルは `overwrite: true` でないと上書きしない（存在確認と書き込みの間の競合も、新規作成で開いて防ぐ）。シンボリックリンクには書かない。
- 出力: 書き出したファイルのパスの一覧（`files`）と、`warnings`（3.3 の warnings と、形式が表現できない情報）。
- 出力形式は、Exporter を実装して登録するだけで足せる構造にする（4.5）。

```json
{ "midi_path": "/home/u/song/vocal.mid", "lines": [ { "phrase": 0, "text": "あおいそらに" } ],
  "format": "csv", "output_dir": "/home/u/song/out", "file_stem": "verse1" }
```

### 4.4 list_export_formats

- 入力: なし（空のオブジェクト）。
- 出力: `{ "formats": [...] }`。形式ごとに `id`、`display_name`、`extensions`、`capabilities`、`options`（JSON スキーマ）、`status`（`stable` / `experimental`）。id 順。
- LLM とユーザーが、使える形式と、その選び方を知るために使う。形式を選んで書き出すのは、ユーザーまたは LLM が、この一覧を見て `format` を指定する形にする。

### 4.5 Exporter の仕組み

形式の追加を、core の他の部分に触れずにできるようにする。この仕組みは、最初のフェーズから入れておく。

```rust
pub trait Exporter: Send + Sync {
    /// 形式の ID（例: "musicxml", "smf-lyrics", "ust"）
    fn id(&self) -> &'static str;
    /// 表示名、拡張子、capabilities、オプションのスキーマ、status
    fn info(&self) -> ExporterInfo;
    fn export(
        &self,
        score: &AlignedScore,
        opts: &serde_json::Value,
        sink: &mut dyn ExportSink,
    ) -> Result<ExportReport, ExportError>;
}

pub trait ExportSink {
    /// 拡張子を受けて 1 ファイルを書き、書いた先（パスなど）を返す
    fn write_file(&mut self, extension: &str, bytes: &[u8]) -> Result<String, ExportError>;
}

pub struct ExporterRegistry { /* id -> Box<dyn Exporter> */ }
```

- `capabilities` の例: `per_note_lyrics`、`hold_notation`、`syllabic`、`tempo_map`、`multi_track`、`phonemes`。形式が表現できない情報は、`ExportReport` の `warnings` に出す。
- 形式固有の処理は `lyricfit-core/src/export/<id>.rs` に閉じ込める。
- ファイル名と置き場所は `ExportSink` が決め、Exporter は拡張子と中身だけを渡す。core にはテスト用の `MemorySink`、MCP 側にはディレクトリに書く sink を置く。
- 形式ごとのオプションは、形式ごとの構造体（未知のキーはエラー）で受け、スキーマを `ExporterInfo.options` に載せる。`null` は既定値として扱う。
- `ExporterRegistry::with_builtin()` が組み込みの形式を登録する。未実装の形式は、一覧に出さない。
- 実装済みの形式（`musicxml` と `smf-lyrics` は `experimental`。各ソフトでの確認（`docs/export-checklist.md`）が済むまで）:

| id | 内容 | オプション | capabilities |
|---|---|---|---|
| `json` | AlignedScore をそのまま JSON に | `pretty`（既定 true） | per_note_lyrics、hold_notation、syllabic、tempo_map |
| `csv` | 1 行 1 音符（`phrase,idx,tick,dur,pitch,kind,surface,reading,syllabic,lang`）。歌詞の無い音符は歌詞の列を空に。改行は LF、クォートは RFC 4180。`=` `+` `-` `@` タブ・CR で始まる欄は、表計算ソフトで数式として実行されないよう先頭に `'` を付ける。ppq・テンポ・拍子は出さず、`FORMAT_OMITS_INFO` で知らせる | なし | per_note_lyrics、hold_notation、syllabic |
| `text` | フレーズごとに `[phrase N \| bar B]`、表層をつないだ行、音符ごとの読み（空白区切り。伸ばしは `ー`、分割の後半は `+`、休みと歌詞なしは `_`）。tick・長さ・音高・syllabic・テンポ・拍子は出さず、`FORMAT_OMITS_INFO` で知らせる | なし | per_note_lyrics、hold_notation |
| `musicxml` | MusicXML 4.0（partwise、1 パート）。下の「MusicXML」 | `japanese`、`hold`、`unsung_notes`、`snap_quarters` | per_note_lyrics、hold_notation、syllabic、tempo_map |
| `smf-lyrics` | 歌詞付き SMF（フォーマット 1）。下の「歌詞付き SMF」 | `japanese`、`hold`、`unsung_notes`、`encoding`、`track_name`、`snap_quarters` | per_note_lyrics、hold_notation、tempo_map |

- 歌声合成ソフト向けの形式は、フェーズ 7 で 6.1 の順に足す。

#### MusicXML

仕様は W3C の MusicXML 4.0 リファレンス（https://www.w3.org/2021/06/musicxml40/musicxml-reference/ ）による。各ソフトの取り込み時の扱いは公式文書が無いため、不明な点はオプションで切り替えられるようにした。

- 文書: DOCTYPE は `-//Recordare//DTD MusicXML 4.0 Partwise//EN`、`<score-partwise version="4.0">`、パートは `P1`（`Voice`）の 1 つだけ（CeVIO AI は最初のパートしか読まない）。拡張子は `musicxml`。
- `<divisions>` は ppq。16383（仕様の推奨上限）を超えるときだけ、全 tick の最大公約数で割る。
- 小節は拍子の格子だけで区切る（拍子が小節の途中で変わったら、その小節は短い 1 小節。小節の数え方は `MeterMap` と同じ）。`AlignedNote.bar` は吸着で次の小節に寄ることがあるため使わない。小節はすべて休符で埋め、全休の小節は `<rest measure="yes"/>`。
- 調の情報が無いため、`<key><fifths>0</fifths>` とし、黒鍵はシャープで綴る。MIDI 60 = C4。音部記号は ト音。
- テンポは `<direction>` の `<metronome>` と `<sound tempo>`。音符の途中で変わるときは `<offset sound="yes">`。
- `<type>` と `<dot>` は、長さが「音価 + 付点 0〜3 個」で表せるときだけ付ける（3 連符などは `<duration>` だけ）。
- 音符の始まりと終わりは、書き出す前に格子へ吸着させる（`export/quantize.rs`。他の形式でも使える）。格子は 32 分音符（ppq/8）と 16 分音符の 3 連（ppq/6）の倍数の和集合で、tick 0 から数える。始まりと終わりを別々に、許容幅 `snap_quarters` 以内で最も近い格子点へ寄せ、遠いほうはそのままにする。吸着で長さが 0 になる短い音符は元の位置に戻し、隣の音符の端を削って重ならないようにする。ppq が 24 で割り切れないときは吸着しない。DAW の MIDI が 1 tick ずれていても、小節線をまたぐ 1 tick の片や、半端な長さの休符が出ない。
- 小節線をまたぐ音符は小節ごとに分け、`<tie>`（音）と `<tied>`（記譜）の両方を付ける。歌詞は最初の片だけ。小節の中では分けない。
- 歌詞は `<lyric number="1">` の `<syllabic>` と `<text xml:lang="ja|en">`。詰め込みは読みをつないで 1 音符に置く。日本語（音符ごとの `lang` が `ja`）は常に `single` で書く。Synthesizer V Studio 2 は `begin` から `end` までの語を先頭の音符にまとめ、`single` にすると音符ごとに分かれる（実際の曲で確認）。英語は `begin`／`middle`／`end` をそのまま書く。
- オプション:
  - `japanese`: `hiragana`（既定）／`katakana`／`romaji`。読み（発音のカタカナ）を変換する。ローマ字はヘボン式寄り（し=shi、つ=tsu、ふ=fu、を=o、ん=n）。「っ」は同じ読みの中で次に子音があれば重ね、それ以外は `cl`。「ー」は直前の母音（フレーズの中で音符をまたいで追う）。変換は `export/kana.rs`。
  - `hold`: `extend`（既定。公式の例に合わせ、伸ばす前の歌詞に `<extend type="start"/>`、途中の伸ばしに `continue`、最後の伸ばしに `stop` だけの `<lyric>`）／`dash`（歌詞 `-`）／`long_vowel`（日本語は `ー`、英語は `-`）。
  - `unsung_notes`: `rest`（既定。行のあるフレーズで使わない音符を休符に）／`note`（音高を残し歌詞なし）。歌詞の無い音符は Synthesizer V で「la」になる報告があるため。
  - `snap_quarters`: 格子に吸着させる許容幅（4 分音符単位）。既定 0.0625（64 分音符。`beat_tolerance_quarters` の既定と同じ）。ppq が 24 の倍数なら、どの tick も最寄りの格子点から ppq/16 以内にあるので、既定ではすべての境界が格子点に寄る（実質的なクオンタイズ）。0 で吸着しない。負数や有限でない値は `InvalidOptions`。
- 行の無いフレーズの音符は、歌詞なしで音高を残す。
- 単独の音符に乗った特殊拍（ー、っ、ん）は `normal` の区切りなので、`hold` の対象外。かなではそのまま出す。
- 英語の綴りの断片が空の音節（W など、文字数が音節数より少ない語）は、伸ばしとして書き、`FORMAT_OMITS_INFO` に語を挙げる。
- 出さない情報（表記、フレーズ番号）は `FORMAT_OMITS_INFO` で知らせる。
- 壊れた入力（音符の重なり・逆順、空、ppq 0 など）は `ExportError::Unsupported` で返す。

#### 歌詞付き SMF

標準 MIDI ファイル（フォーマット 1）に、歌詞を Lyric メタイベント（FF 05）で入れる。拡張子は `mid`。検証・吸着・歌詞の役割の決定（伸ばし、綴りが空の音節、ローマ字の状態）は MusicXML と共有する（`export/notes.rs`）。

- ファイル: 分解能は ppq（0 と 0x7FFF 超は `Unsupported`）。トラック 0 は指揮トラックで、テンポ（FF 51、マイクロ秒は 60,000,000 / bpm を丸めた値で、1〜0xFFFFFF の外は `Unsupported`）と拍子（FF 58、分母は 2 の累乗、クロック 24、32 分音符 8）だけを置く。最後の音符の終わりより後の変更は書かない。入力にテンポが無ければ書かない（既定値を作らない）。トラック 1 が歌声で、音符を書いて最後の音符の終わりで閉じる。
- 音符: チャンネル 0（MIDI の 1）、ベロシティ 100、NoteOn と NoteOff（0x80、ベロシティ 0）。歌詞なし（`lyric: null`）の音符は歌詞を付けずに書く。分割した音符は別々の音符で、後半も自分の読みを持つ。詰め込みの読みはつながった 1 つの歌詞。
- 歌詞は音符の NoteOn と同じ tick に置く。同じ tick の中では NoteOff、Lyric、NoteOn の順。差分時間が 28 ビットを超えるときは `Unsupported`。
- テキスト系のメタイベント（FF 01〜04、06、07）は、`track_name` を指定したときのトラック名（FF 03、トラック 1 の tick 0）以外は一切書かない。
- オプション:
  - `japanese`: MusicXML と同じ（`hiragana` 既定／`katakana`／`romaji`）。英語は綴りの断片をそのまま書く。
  - `hold`: `dash`（既定。歌詞 `-`）／`long_vowel`（日本語は `ー`、英語は `-`。言語は伸ばす元の語の言語）／`none`（伸ばす音符に歌詞を付けない）。
  - `unsung_notes`: MusicXML と同じ。`rest`（既定）は歌わない音符を書かず、`note` は歌詞なしの音符として書く。
  - `encoding`: `utf8`（既定）／`shift_jis`。Shift_JIS で書けるのは、ASCII の印字文字（0x20〜0x7E）、ひらがな（U+3041〜U+3093）、カタカナ（U+30A1〜U+30F6）、長音（ー）だけ（依存を足さず、小さな変換で書く）。ほかの文字（ゔ、漢字など）は、置き換えずに `Unsupported` を返す。歌詞とトラック名に適用する。
  - `track_name`: 既定 `null`。指定すると、トラック 1 の先頭に FF 03 を書く。
  - `snap_quarters`: MusicXML と同じ検証と吸着。既定 0（吸着しない）。
- 英語の綴りの断片が空の音節は、伸ばしとして書く（`hold` に従う）。`syllabic` は MIDI に載せる場所が無い。
- 出さない情報は `FORMAT_OMITS_INFO` で知らせる。表記、フレーズ番号、英語の `syllabic`（begin／middle／end があるとき）、綴りが空の音節（語を挙げる）。

## 5. 検証ロジック

### 5.1 日本語の読みとモーラ

- 読みとアクセントは jpreprocess で取る。
- 辞書（naist-jdic のビルド済みデータ）はリポジトリに置き、自前で実行ファイルに埋め込む（`docs/spike-jpreprocess.md` の案 B）。`naist-jdic` feature は使わない。この feature はビルド時に辞書をネットワークから取得するため、オフラインでビルドできず、取得元にも依存するから。
  - 置き方: jpreprocess の配布物 `naist-jdic-jpreprocess.tar.gz`（v0.17.0、16.5 MB）を無加工で `lyricfit-jdic/dict/` に置く。Git LFS は使わない。`lyricfit-jdic` の build.rs が、上流の `prebuilt.json` と同じ MD5 を照合して `OUT_DIR` に展開し、`include_bytes!` で埋め込む。辞書を別 crate にしたのは、core を変えるたびに 43 MB を埋め込み直さないため。著作権表示は `lyricfit-jdic/NOTICE.txt`。
  - 互換性: ビルド済み辞書は、作った jpreprocess と同じ版でしか使えない。`jpreprocess`、`jpreprocess-core`、`jpreprocess-njd` を `=0.17.0` に固定し、更新するときは辞書を同じ版の配布物に差し替え、build.rs の MD5 も変える。取り違えは、既知の文（「橋を渡る」）の読みとアクセント型を確かめるテストで検出する。
- モーラの数え方
  - 拗音（ゃゅょ）は直前の仮名と合わせて 1 モーラ。
  - 外来語の小書き母音（ァィゥェォ）も直前と合わせて 1 モーラ（例: ファ、ティ）。
  - 促音（っ）、撥音（ん）、長音（ー）は、それぞれ 1 モーラ。
  - 特殊拍（っ、ん、ー）は、種別を持たせておく。歌唱では、独立した音符を持つ場合と、前の音に含まれる場合があるため、整列のコストで扱う。
- 漢字と数字が混ざった語の読みは、解析結果をそのまま使う。読めない語と、読みを推測した語は警告する。英字は日本語の解析に渡さず、英語として解析する（5.5）。
  - `UNKNOWN_WORD`: 品詞が記号でモーラ数 0 になった語のうち、入力側の文字が記号・句読点・空白でないもの（辞書にない漢字など）。モーラ数が数えられない。
  - `NUMBER_READING`: 数字を読みに変換した（「3時」→ サンジ）。意図した読みでないことがあるため、かな書きを勧める。
- 辞書にないかな列の誤分割（「ほげらっちょ」→「らっち」+「ょ」）は、語頭の単独の小書きャュョァィゥェォを直前の語に吸収して、直前のモーラと結合する。
- モーラ数は、発音（`get_pron()`）のモーラ列で数える。特殊拍は jpreprocess の `MoraEnum` で判定する（促音 `Xtsu`、撥音 `N`、長音 `Long`。読点 `Touten` は単位にしない）。拗音と外来語の小書き母音は、列挙子が多いため、モーラの表記（2 文字目の小書き仮名）で判定する。表記の読み（`get_read()`、「は」「へ」「とう」）は表示用に別に持つ。
- 入力上の位置: jpreprocess は入力を全角化し、数字を漢数字にするため、元の文字列との対応が返らない。入力を同じ関数（`normalize_text_for_naist_jdic`）で 1 文字ずつ正規化した対応表を作り、語の表層を先頭から順に当てる。当たらない語（数字の読みなど）は位置を持たない。
- 解析結果の型は `lyricfit_core::lang` の `LyricLine`（語、歌う単位、アクセント句、警告）。1 つの言語の処理は `LanguageAnalyzer` trait の実装（日本語は `JapaneseAnalyzer`、英語は `EnglishAnalyzer`）に置く。行全体の解析は `LineAnalyzer` trait（実装は `LyricsAnalyzer`）が、行の言語を受け取って担う。英語は、歌う単位の種別 `UnitKind::Syllable` と、歌う単位の `stress`、`phonemes`、語の `lang`、`alt_unit_counts` を使って同じ型で返す。
- 表層とモーラの対応は、形態素の単位までしか取れない（漢字 1 字ごとの読みは取れない）。

### 5.2 整列（動的計画法）

1 フレーズの音符列と、1 行のモーラ列を対応づける最小コストの割り当てを求める。実装は `lyricfit_core::align`。

- 状態: (消費した音符数 i, 消費したモーラ数 j, 直前の操作 last)。last は Start / Sung / Rest / Dropped。伸ばす遷移は直前の音符が歌われていたときだけ許し、アクセントの照合は直前のモーラが直前の音符に乗っていたときだけ行う。係数を設定で変えても不正な経路が出ないよう、重みでなく遷移の条件で防ぐ。
- 遷移

| 遷移 | 音符 | モーラ | 条件 | 係数（既定） | 違反 |
|---|---|---|---|---|---|
| sing | 1 | 1 | なし | 0 | なし |
| pack_special（特殊拍の同居） | 1 | 2 | 2 つ目が ッ・ン・ー | `pack_special`（0.2） | なし |
| pack（詰め込み） | 1 | 2 | `allow_pack`、`two_mora`、2 つ目が特殊拍でない | `pack`（2.0） | `PACK_USED` |
| split（音符の分割） | 1 | 2 | `allow_split`、`two_mora` | `split`（3.0） | `SPLIT_USED` |
| hold（前のモーラを伸ばす） | 1 | 0 | 直前が Sung | 候補の音符は `melisma`（0.5）、それ以外は `melisma_forced`（3.0） | 候補でなければ `MORA_UNDERFLOW` |
| rest（音符を使わない） | 1 | 0 | なし | `unused_note`（8.0） | `MORA_UNDERFLOW` |
| drop（モーラが乗らない） | 0 | 1 | なし | `dropped_mora`（8.0） | `MORA_OVERFLOW` |

- 特殊拍の同居（カン、ガッ、コー を 1 音符で歌う）は普通の歌い方なので、`allow_pack` と音符の長さに関係なく許し、違反にしない。
- rest と drop はどこでも使えるので、どんな行とフレーズにも解がある。同コストの経路があるときの選び方は、探索の順で決まる（同じ入力には同じ結果を返す）。そのため、モーラが余ると、行の先頭のモーラが乗らない側に回ることがある。
- 「メリスマ候補」と「2 モーラ載る長さ」は、Melody の `melisma_candidate`、`two_mora`（3.1）をそのまま使い、capacity と判定を揃える。
- 位置のコスト。音符の頭に乗るモーラ（sing、pack_special、pack、split の 1 つ目）で数える。

| 項目 | 条件 | 係数（既定） | 違反 |
|---|---|---|---|
| 強拍の助詞 | 頭のモーラの語が助詞（`WordClass::Particle`）。strong で係数そのまま、medium で `medium_beat_factor`（0.5）倍 | `particle_on_strong`（1.5） | strong のときだけ `PARTICLE_ON_STRONG_BEAT` |
| 強拍の特殊拍 | 頭のモーラが ッ・ン・ー。拍の扱いは上と同じ | `special_on_strong`（1.5） | strong のときだけ `SPECIAL_MORA_ON_STRONG_BEAT` |
| 強拍の強勢のない音節 | 頭の音節の `stress` が `Unstressed` で、語が 2 音節以上（`stress_monosyllables` が true のときは 1 音節語も）。拍の扱いは助詞と同じ | `unstressed_on_strong`（1.5） | strong のときだけ `ENGLISH_STRESS_MISMATCH` |
| 長音符の閉音節 | `long` の音符に最後に置いたモーラが ッ・ン | `closed_on_long`（1.0） | `CLOSED_SYLLABLE_ON_LONG_NOTE` |
| アクセントの食い違い | 5.4 | `accent_mismatch`（0.3） | `ACCENT_CONTOUR_MISMATCH` |

- どのコストも 1 回の遷移だけで決まるので、`total_cost` は DP の最小値と、項目別の内訳（`cost_breakdown`）の合計に一致する。
- 判定には言語に依存しない材料（`WordClass`、`UnitKind`、`Stress`、アクセント句）だけを使う。日本語と英語は同じ型に乗せる。
- `stress_monosyllables`（既定 false）: 1 音節語の強勢は判定しない。CMUdict の 1 音節語の強勢は機能語で揺れが大きい（of は強、the は弱）ため。
- 係数の既定値は仮置き。評価データで調整する（8 章）。

### 5.3 違反の出力形式

```json
{
  "code": "PARTICLE_ON_STRONG_BEAT",
  "severity": "warn",
  "phrase": 2,
  "note_idx": 0,
  "mora_idx": 5,
  "message_ja": "助詞「は」が強拍に乗っています。語を入れ替えるか、助詞を弱拍に回してください。"
}
```

`severity` は `error` / `warn` / `info`。実装済みのコード:

| コード | severity | 出し方 |
|---|---|---|
| `MORA_OVERFLOW` | error | 行ごとに 1 件。乗らないモーラの数と表記、削る数を示す。英語の語に、より少ない音節数の別の発音があれば、「every は 2 音節でも歌えます」と添える |
| `MORA_UNDERFLOW` | 使われない音符があれば error、無理に伸ばす音符だけなら warn | 行ごとに 1 件。音符の数と位置、足すモーラ数を示す。より多い音節数の別の発音があれば、同様に添える |
| `PARTICLE_ON_STRONG_BEAT` | warn | 発生ごと |
| `SPECIAL_MORA_ON_STRONG_BEAT` | warn | 発生ごと |
| `CLOSED_SYLLABLE_ON_LONG_NOTE` | warn | 発生ごと |
| `ACCENT_CONTOUR_MISMATCH` | info | 発生ごと |
| `ENGLISH_STRESS_MISMATCH` | warn | 発生ごと。強勢のない音節と、強勢のある音節を示す |
| `PACK_USED`、`SPLIT_USED` | info | 発生ごと |
| `UNKNOWN_WORD` | warn | 言語処理の警告を写す |
| `NUMBER_READING` | info | 言語処理の警告を写す |
| `ESTIMATED_SYLLABLES` | warn | 辞書にない英単語の音節数を推定した。言語処理の警告を写す |
| `MISSING_REQUIRED_PHRASE` | error | 必須フレーズ（4.2 の `must_include`）ごと。`phrase` を指定したときはそのフレーズ番号、省略したとき（渡した行のどこにも無い）は `phrase` が `null`。指定したフレーズの行を渡していないときも出す |

未実装のコード: `WORD_SPLIT_ACROSS_PHRASE`（行とフレーズを 1 対 1 で対応させる間は起きない）。

`phrase` は曲全体に関わる違反（必須フレーズが渡した行のどこにも無い）では `null`。それ以外は必ずフレーズ番号を持つ。

`mora_idx` は行内のモーラ（英語では音節）の番号。メッセージの「モーラ」は、行の単位がすべて音節なら「音節」、混在なら「モーラ（音節）」と書く。

`note_idx` は、Melody の `idx`（曲全体での音符の通し番号）を使う。

LLM が直しやすいよう、必ず位置（フレーズ、音符、モーラ）と、直し方のヒントを日本語で添える。

### 5.4 アクセントとメロディの照合

- 日本語のアクセント句ごとに高低の型を求め、隣り合う音符の音高の上下と比べる。
- 歌唱ではアクセントが無視されることも多いので、重みは小さくし、警告にとどめる。
- アクセント情報は、jpreprocess の NJD ノード列から取る（`docs/spike-jpreprocess.md`）。`chain_flag` でアクセント句を組み、句の先頭ノードの `accent()` を句のアクセント型とする。高低パターンは型から計算する。
- jlabel（フルコンテキストラベル）からは取らない。句末の平板型と尾高型を区別できないため。
- 句内のモーラ位置 k（0 始まり）、句のモーラ数 m、型 a の高低: a = 1 は k = 0 が H、他は L。それ以外は k = 0 が L、k ≥ 1 は「a = 0、a ≥ m、k < a のいずれか」なら H、そうでなければ L（句の中では、a ≥ m は平板型と同じ）。
- 照合: 同じ句の隣り合うモーラ j-1、j で高低が変わるとき、高低の向きと、それぞれが乗る音符の音高の向きが逆なら食い違いとする。同じ高さの音符と、同じ音符に詰めたモーラは比べない。

### 5.5 英語

- 辞書は CMUdict（cmusphinx/cmudict、2024-12-17 のコミット `0f8072f`）を無加工で `lyricfit-core/dict/cmudict/` に置き、`include_str!` で埋め込む。由来とライセンスは同ディレクトリの `SOURCE.md` と `LICENSE`。実行ファイルは約 3.6 MB 増える。
- `EnglishAnalyzer::new()` が起動時に 1 度だけ辞書を読み、語から発音の一覧への表を作る（約 40 ms）。異なる語は約 12.6 万。発音は `word(2)` の別形も、ファイルの順に持つ。
- 語の切り出し: 英字（半角・全角）の連なり。英字に挟まれたアポストロフィ（`'` と `’`）は語の一部。ハイフンやその他の文字は語を区切る。辞書は小文字の半角にそろえて引く。語の `surface` は入力のまま、`span` は入力上の char 位置。数字の連なりは語にせず、`UNKNOWN_WORD` を出して綴りで書くよう促す。
- 辞書にある語: 最初の発音を歌う単位にする。2 つ目以降の発音の音節数は、最初の発音と異なるものだけを昇順・重複なしで `alt_unit_counts` に持ち、違反メッセージで案内する（every は 3 音節、別の発音で 2 音節）。
- 音節への分割（音素）: 母音（末尾が強勢の数字の音素）を核にする。語頭の子音は最初の音節に、語末の子音は最後の音節に入れる。母音の間の子音は最大オンセットで分け、次の音節の頭になれる最長の末尾を次に寄せる（extra は EH1 K | S T R AH0）。音節頭になれる並びは、NG を除く単独の子音、`P R`・`S T` などの 2 子音、`S T R`・`S P L` などの 3 子音の表で決める。強勢は母音の数字（1 が `Primary`、2 が `Secondary`、0 が `Unstressed`）。母音のない語（hmm など）は全体を 1 音節とし、強勢は持たない。
- 綴りの区切り（`SungUnit.text`、`Word.reading`）: 音節数 N に合わせて表層を N 個の断片に分ける。連結すると表層に戻る（大文字・アポストロフィも保つ）。母音字（a e i o u、y は語頭と母音の前を除く）の連なりを核にし、語末の発音されない e（`-e`、`-es`、`-ed`。子音 + `le` は音節にする）は数えない。核が多ければ最も間隔の狭い隣り合う 2 つをまとめ、少なければ無音の e を戻し、母音字の連なりを割り、最後に最も長い断片を割る。核の間の子音は、1 つなら次の断片へ、2 つ以上なら最初の子音の後で切る。ただし `ch sh th ph wh gh qu` は分けず、`ck`、`ng` は前に付け、閉鎖音 + `l`/`r` の 2 子音は次に寄せる。文字数が N に満たないときは、先頭に表層全体を置き、残りは空にする。辞書の全語で、文字数が N 以上なら空の断片が出ないことをテストで確かめている。
- 辞書にない語: 母音字の連なり（上と同じ規則で、`'s` を除く）の数を音節数と推定する。文字があれば最低 1。強勢と音素は持たず、`ESTIMATED_SYLLABLES` を出す。
- 日英混在の行は `LyricsAnalyzer` が扱う。文字を英語（英字、英字に挟まれたアポストロフィ）、日本語（かな、カタカナ、半角カナ、漢字、々、〆、日本語の句読点）、文字種で決まらない文字（空白、ASCII の記号、数字など）に分け、決まらない文字は行の言語にして、同じ言語の連続した区間ごとに該当する解析器に渡す。結果は、語の位置、歌う単位の番号、語の添字、アクセント句の範囲を区間の位置だけずらして 1 つの `LyricLine` にまとめる。アクセント句は日本語の語だけを含む。1 つの言語だけの行は 1 回の呼び出しで解析する。

## 6. 技術選定の経緯（2026-12-09 時点の調査）

Go と Rust を比較して、Rust を選んだ。決め手は日本語のアクセント情報。

| 項目 | Rust | Go |
|---|---|---|
| 日本語解析 | jpreprocess（OpenJTalk の Rust 書き直し）、lindera | kagome（IPADIC と UniDic を埋め込める） |
| アクセント | jpreprocess に、アクセント句などの構造あり。API 上の詳細な文書は薄い | 取得できる確認ができず、OpenJTalk の Go 移植も見つからなかった |
| MCP SDK | 公式の rmcp（stdio と Streamable HTTP） | 公式の Go SDK |
| MIDI | midly | gomidi/midi v2 |
| 英語辞書 | cmudict-fast（2021 年が最終） | 古い（2015 年） |

- jpreprocess: https://github.com/jpreprocess/jpreprocess （BSD-3-Clause。`naist-jdic` feature で辞書を埋め込めるが、ビルドに数分かかることがある）
- rmcp: https://docs.rs/crate/rmcp （3.13.0 を使う。features は `server`、`macros`、`transport-io`。HTTP の transport は入れない）
- 英語辞書はどちらの言語でも、自前のパーサーを書くのが現実的。

### 6.1 出力形式の調査メモ（2026-12-09 時点、要再確認）

歌声合成ソフトが取り込める形式（公式ドキュメントやフォーラムによる。ソフトの版で変わる）。

| ソフト | 取り込める形式 |
|---|---|
| Synthesizer V Studio 2 | MIDI、MusicXML など。公式ドキュメントは「歌詞の取り込みは MusicXML のほうが MIDI より正確なことが多い（特に英語。言語で差がある）」と説明している。独自形式 `.svp` は JSON |
| VOICEVOX（ソング） | MIDI、MusicXML、UST（二次情報のため要確認） |
| CeVIO AI | MIDI、MusicXML |
| OpenUtau | `.ustx`（YAML）、`.ust`、`.vsqx`、`.mid` |
| VoiSona | UST、SVP、MIDI、CCS、独自形式 |

- Synthesizer V のドキュメント: https://sv2.docs.dreamtonics.com/en/project
- 取り込み形式の一覧（フォーラムの回答。古い可能性）: https://forum.synthesizerv.com/t/topic/3002
- OpenUtau: https://github.com/openutau/OpenUtau/wiki/Getting-Started
- CeVIO AI: https://cevio-ai-en.pages.dev/songtrack/fileimport

注意点と方針:

- MIDI の歌詞は、歌詞メタイベント（FF 05）で入れる。ただし、MuseScore から出した MIDI を Synthesizer V に取り込んだとき、パート名が歌詞の先頭として解釈されて、歌詞が 1 音ずれた報告がある（https://musescore.org/en/node/377453 。原因はフォーラムの投稿者も未確認）。`smf-lyrics` は、トラック名などのテキストイベントを既定で一切出さず、`track_name` を指定したときだけトラック名を書く。
- UtaFormatix は、多くの歌声合成ソフトの形式を相互に変換でき、内部形式 `.ufdata`（JSON）を公開している（https://github.com/sdercolin/utaformatix3 、https://github.com/sdercolin/utaformatix-data ）。`.ufdata` を出せれば、UST、USTX、SVP、VPR、VSQX、CCS などへの変換経路になる。ただし、歌詞や音素の表現は形式ごとに統一された規格がない。
- 実装の優先順位の案: 1. MusicXML、2. 歌詞付き SMF、3. UST / USTX、4. ufdata、5. SVP（スキーマを調べてから）。

上の調査は検索結果にもとづく。バージョンや API は、実装時に必ず再確認すること。

MusicXML の実装時（2026-12-10）に確かめたこと:

- CeVIO AI は、複数のパートがあると最初のパートだけを読む。読み書きは UTF-8（https://cevio-ai-en.pages.dev/songtrack/fileimport 。非公式の英訳ミラー）。
- Synthesizer V は、タイの後半を別の音符として取り込み「la」を入れたという報告がある（https://forum.dreamtonics.com/t/2-2-0b2-lyric-import-problems-from-musicxml-and-midi/7250 。β 版の頃のフォーラム）。メリスマは語の頭に歌詞を置き、延長線（extend）を付けるとよいという報告もある（https://forums.steinberg.net/t/melismas-dorico-to-synthesizer-v/1016848 、2025 年 12 月）。
- VOICEVOX の MusicXML の取り込みについては、公式の情報が見つからなかった。
- 歌詞の無い音符、延ばしの記号（`-`、`ー`）、かな・ローマ字の扱いは、どのソフトも文書に無い。実機での確認結果は `docs/export-checklist.md` に記録する。

歌詞付き SMF の実装時（2026-12-11）に確かめたこと:

- CeVIO AI は、MIDI の歌詞の文字コードを取り込み時に選べ、既定は Shift_JIS（ANSI）。文字化けしたら UTF-8 に切り替えるよう案内している。書き出しは Shift_JIS。トラックは一覧から選んで取り込む（https://cevio-ai-en.pages.dev/songtrack/fileimport 。非公式の英訳ミラー）。
- OpenUtau は、FF 05 だけを歌詞として読み、トラック名（FF 03）はパート名に使う。歌詞は NoteOn と同じ tick にあるものだけを対応させる（同じ tick の中の順序は問わない）。歌詞 `-` は伸ばしとして読む。歌詞の無い音符には既定の歌詞が入る。文字コードは自動判定で、確信度が低ければ UTF-8。書き出しは UTF-8（https://github.com/stakira/OpenUtau の `OpenUtau.Core/Format/MidiWriter.cs` 。2026-12-11 の master）。
- VoiSona は 1.17.0（2026-03-25）で MIDI の歌詞の読み書きに対応した。文字コードの記述は無い（https://voisona.com/song/news_detail/162/ ）。
- Synthesizer V Studio 2 と VOICEVOX は、MIDI の歌詞の文字コード、読むイベントの種類、伸ばしの記号についての文書が見つからなかった。MuseScore の報告（上の注意点）は、スレッドを読めず検索結果の要約だけで確かめた。
- MIDI の歌詞の推奨（RP-017、RP-026）は全文を読めていない。RP-017 は歌詞を ASCII に限り、RP-026 で多バイト文字を扱えるようにした、という概要だけを確かめた（https://midi.org/smf-lyric-meta-event-definition/ ）。

## 7. 開発フェーズ

各フェーズの終わりに、動くものと、短い記録を残す。

### フェーズ 0: 調査（スパイク）

- 目的: jpreprocess から、読み、モーラ、アクセント句、アクセント型が取れるかを確かめる。
- 内容: `lyricfit-core/examples/accent_probe.rs` で、次の文を解析して出力する。「雨が降る」「飴をなめる」「橋を渡る」「箸で食べる」「ありがとう」「今日はいい天気」。
- 完了条件: `docs/spike-jpreprocess.md` に、取れる情報と取り出し方、取れない情報と代替案をまとめる。辞書を埋め込んだときのビルド時間とバイナリサイズも記録する。
- 取れない場合の代替: アクセント照合を後回しにして、モーラ数と読みだけで進める。または別の方法を検討する。

### フェーズ 1: SMF 解析

- `midly` で SMF を読み、Melody（3.1）を出す。
- テンポ変更、拍子変更、複数トラック、重なった音符に対応する。
- 完了条件: `fixtures/public` の曲で、期待どおりのフレーズと強拍が出る。

### フェーズ 2: 日本語のモーラ処理

- 読みからモーラ列を作る（5.1）。表駆動のテストを書く。
- 完了条件: 拗音、促音、撥音、長音、外来語表記のテストが通る。

### フェーズ 3: 整列と検証（日本語）

- 動的計画法による整列（5.2）と、違反の出力（5.3）。
- 完了条件: 著作権切れの唱歌・童謡の正しい歌詞が、少ない違反で整列される。わざと壊した歌詞では、期待する違反が出る。

### フェーズ 4: 英語

- CMUdict の埋め込みと、音節数、強勢の処理。
- 完了条件: 著作権切れの英語の曲で、フェーズ 3 と同様の確認ができる。

### フェーズ 5: MCP サーバー

- `rmcp` で 4 つのツール（`analyze_melody`、`check_lyrics`、`export_alignment`、`list_export_formats`。4 章）を公開する。
- Exporter の仕組み（4.5）を入れ、`json`、`csv`、`text` の 3 形式を登録する。`AlignedScore`（3.3）への変換もここで実装する。
- 完了条件: Claude Code から接続して、`analyze_melody` から `check_lyrics`、`list_export_formats`、`export_alignment` までが動く。

### フェーズ 6: skill とプラグイン化

- 歌詞を書くための skill（ストーリーと作風の聞き取り、イメージのメモ、フィットの二段階、違反と `fit` を受けた書き直し、最大 3 回）。
- MCP サーバーと skill を、Claude Code のプラグインにまとめる。
- 実際のプロジェクトの曲で使ってみて、歌いにくかった箇所のメモを残す（8 章）。

構成:

```
plugin/
  .claude-plugin/plugin.json   # name: lyricfit。network.hosts は空
  .mcp.json                    # サーバー名 lyricfit。sh で ${CLAUDE_PLUGIN_ROOT}/server/run.sh を起動する
  server/
    run.sh                     # OS と CPU を見て、下のどれかを exec する
    <OS>-<CPU>/lyricfit-mcp    # darwin-arm64、darwin-x86_64、linux-x86_64。開発中は手でコピーする（コミットしない）
  skills/write-lyrics/
    SKILL.md                   # 作詞の手順。/lyricfit:write-lyrics で呼ぶ
    violations.md              # 違反コードごとの直し方
```

- 読み込みは `claude --plugin-dir ./plugin`。利用者向けのインストールの経路は、フェーズ 8。
- ツール名は `mcp__plugin_lyricfit_lyricfit__<tool>`。skill の `allowed-tools` には、ファイルを書かない 3 つ（`analyze_melody`、`check_lyrics`、`list_export_formats`）だけを入れる。`export_alignment` は毎回ユーザーの許可を通す。
- skill の書き直しの規則: 対象は `error` と `warn` と、`check_lyrics` の行ごとの `fit` で、ユーザーが指定していない伸ばし・詰め込み・分割・未使用・溢れがある行。`info` の違反は伝えるだけ。歌詞は 1 音符 1 音（`capacity.typical`）ちょうどを目標にする。1 セクションにつき、書き直して呼び直すのは 3 回まで。残ったら、受け入れる、整列の設定を変える、ユーザーが直す、の選択肢を示す。
- skill は、`midi_path` と `output_dir` を絶対パスで渡し、旋律を常に `midi_path` で渡す。部分的な確認では、`must_include` は、フレーズを指定し、そのフレーズの行を今回渡すものだけにする（フレーズを省くと渡した行の中だけを探し、行を渡していないフレーズを指定するとエラーになるため）。残りは全体の確認で渡す。
- 歌いにくかった箇所のメモは、`docs/usage-notes-template.md` を写して `fixtures/private/notes/` に書く（未発表の歌詞を含むため、コミットしない）。

### フェーズ 7: 歌声合成ソフト向けの出力形式

- Exporter（4.5）を、6.1 の優先順位で足していく。MusicXML、歌詞付き SMF、UST / USTX、ufdata、SVP の順。
- 各 Exporter は、`capabilities` を宣言し、表現できない情報は `warnings` で返す。
- 日本語歌詞をかなとローマ字のどちらで渡すか、英語の音節分割をどう渡すかは、`options` にする。
- 検証: 著作権切れの曲の整列結果を、各形式で書き出す。ユーザーが Synthesizer V、VOICEVOX、CeVIO AI などで開いて確認する。確認項目の表（形式 × ソフト × 結果）を `docs/export-checklist.md` に作り、結果を記録する。
- 各 DAW が歌詞付き SMF を取り込めるかの確認も、ユーザーが手動で行う。
- 確認用のサンプルは `cargo run -p lyricfit-core --example export_samples -- <dir>` で、fixtures/public の曲を形式とオプションの組ごとに書き出す。fixtures/public の MIDI は `examples/make_public_fixtures.rs` で生成する。
- 進み具合: MusicXML（`experimental`、各ソフトでの確認待ち）。歌詞付き SMF（`experimental`、各ソフトでの確認待ち）。

### フェーズ 8: 配布

- 目標: 利用者が `/plugin marketplace add <owner>/<repo>` と `/plugin install lyricfit@<marketplace>` だけで使えるようにする。Rust などの開発環境は要らない。
- 対応: macOS arm64・x86_64、Linux x86_64、Windows x86_64。Linux は musl で静的にリンクし、glibc の版に縛られないようにする（速さは glibc 版と同じだった）。
- マーケットプレイスでのプラグインの取得元は `archive`（HTTPS の zip、`sha256` で固定）にする。git リポジトリにはバイナリを置かない（Git LFS は使えず、1 版で約 230 MB が履歴に残るため）。
- プラグインは 2 つ。マーケットプレイスの名前は `lyricfit`（`/.claude-plugin/marketplace.json`）。
  - `lyricfit`: macOS と Linux 用。zip に 3 つのバイナリを入れ、`.mcp.json` は `sh ${CLAUDE_PLUGIN_ROOT}/server/run.sh` を起動する。`run.sh` が `uname` で OS と CPU を見て、`server/<OS>-<CPU>/lyricfit-mcp` を exec する。zip の展開で実行ビットが落ちていれば、`run.sh` が付け直す。`run.sh` の分岐は `scripts/test-run-sh.sh`（`uname` を偽物に差し替える）で確かめ、リリースの CI では、作った zip を展開して `run.sh` から起動できることも確かめる。zip は約 61 MB。
  - `lyricfit-windows`: Windows 用。`sh` が無い環境があるため、`.mcp.json`（`packaging/windows/.mcp.json`）が `server/lyricfit-mcp.exe` を直接起動する。zip は約 20 MB。
  - どちらも `plugin.json` の `name` は `lyricfit`。コンポーネントの名前空間は `plugin.json` の `name` で決まるため、ツール名（`mcp__plugin_lyricfit_lyricfit__*`）と skill（`/lyricfit:write-lyrics`）は同じになる。インストールと有効化の名前は、マーケットプレイスのエントリ名（`lyricfit-windows`）になる。
- バイナリは、プラグインのトップレベルの `bin/` ではなく `server/` に置く。トップレベルの `bin/` は Bash ツールの PATH に足され、claude.ai と Cowork ではそのプラグインがインストールされず、組織への同期でも拒否されるため。
- zip の中身: `plugin/` の `.claude-plugin/`、`.mcp.json`、`skills/`、`server/`、`LICENSE-MIT`、`LICENSE-APACHE`、`licenses/`（naist-jdic の `NOTICE.txt`、CMUdict の `LICENSE`、依存クレートのライセンス一覧 `THIRD_PARTY_LICENSES.html`）。プラグインのファイルは zip の最上位に置く。依存クレートの一覧は `cargo about`（`about.toml` の許可リスト、`about.hbs`）で作る。許可リストに無いライセンスの依存が増えると、リリースが止まる。
- 版は `plugin.json` の `version` にだけ書く（マーケットプレイスのエントリには書かない）。`plugin.json` の版は `sha256` より優先されるため、リリースのたびに上げないと更新が届かない。`Cargo.toml` の workspace の版とそろえる。
- リリースの手順（`.github/workflows/release.yml`）:
  1. `plugin.json` と `Cargo.toml` の版を上げて main にマージする。
  2. `v<版>` の tag を push する。CI が版の一致を確かめ、4 つの OS でビルドし、起動を確かめ（`initialize` に応答するか）、`scripts/package-plugin.sh` で 2 つの zip を作る。
  3. CI が GitHub Release を作って zip を置き、`scripts/write-marketplace.sh` で `marketplace.json` の `url` と `sha256` を新しい版に向ける PR を作る。
  4. その PR をマージすると、利用者に届く（`/plugin marketplace update lyricfit`。サードパーティのマーケットプレイスは、既定で自動更新されない）。
  - ワークフローや `plugin/`、`scripts/` などを変えた PR と、手動の起動（`workflow_dispatch`）では、zip を成果物に置くだけで、Release と PR は作らない。
  - PR を作るには、リポジトリの設定で「Allow GitHub Actions to create and approve pull requests」を有効にする。PR の作成は Release と別のジョブにしてあり、失敗してもそのジョブだけ再実行できる。
  - 第三者の action は commit SHA で固定している。
- 採らない方法:
  - 初回起動時にバイナリをダウンロードする。実行時にネットワークへ出ない原則（設計原則 2）に反する。`SessionStart` hook で取得しても、MCP サーバーの起動を hook の完了まで待たせる仕組みが文書に無い。
  - npm（npx）や PyPI（uvx）のパッケージにする。利用者の環境に Node や uv が要る。
- Claude Code のプラグインの仕組みで確かめたこと（2026-12-11 時点の文書）:
  - プラグインの取得元は、マーケットプレイス内の相対パス、`github`、`url`（git）、`git-subdir`、`npm`、`archive`、`command`。インストール時にスクリプトを実行する仕組みは無い（`npm` の取得元でも install scripts は走らない）。
  - OS や CPU によって、プラグインの中身や MCP の設定を切り替える仕組みは無い。
  - git の取得元では、Git LFS の実体は取得されず、ポインタのファイルが届く。
  - `archive` の上限は、ダウンロード 256 MiB、展開後の 1 ファイル 512 MiB、合計 1 GiB。
  - インストールしたプラグインは `~/.claude/plugins/cache/` に版ごとに複製され、`${CLAUDE_PLUGIN_ROOT}` は版が変わると変わる。版をまたいで残す場所は `${CLAUDE_PLUGIN_DATA}`。
  - プラグインの MCP サーバーは、プラグインを有効にすると個別の承認なしで起動する。インストール時には「プラグインはコードを実行できる」という警告が出る。
  - 文書: https://code.claude.com/docs/en/plugins/marketplace-reference 、https://code.claude.com/docs/en/plugins/host-marketplace 、https://code.claude.com/docs/en/plugins/loading 、https://code.claude.com/docs/en/plugins/manifest-reference 、https://code.claude.com/docs/en/plugins/components 、https://code.claude.com/docs/en/plugins/security
- 未確定の点（Linux と Windows での実際のインストール、プロダクト名）は 9 章に置く。

## 8. 評価の方針

自作曲にはまだ完成した歌詞がないため、次の 2 段階で評価する。

1. 著作権が切れた曲（唱歌・童謡・伝承曲）で、整列の正しさと、壊した歌詞での違反検出を確かめる。権利状況は 1 曲ずつ確認し、`fixtures/public/SOURCES.md` に出典を書く。
2. 実際に使うプロジェクトの曲で歌詞を作り、実際に歌って（または歌声合成で）歌いにくい箇所をメモする。そのメモをもとに、コスト関数の係数を調整する。MIDI は `fixtures/private/` に置き、コミットしない。

## 9. 未確定事項とリスク

- 辞書を埋め込むと、実行ファイルは release で約 48 MB になる（Linux で計測）。MCP サーバー（`lyricfit-mcp`）は、英語の辞書と rmcp を含めて約 58 MB。macOS（arm64、x86_64）と Linux（musl）は約 57 MB だった（CI、フェーズ 8）。
- 拍の粒度。2 拍目・4 拍目と裏拍はすべて weak 扱いのため、2 拍目に強勢が乗るかどうかは区別できない。強勢の判定は strong と medium だけで行う。
- 英語の発音は辞書の最初の発音だけを使う。別の発音は音節数の案内にとどまり、強勢や音素は使わない。
- 英語の綴りの音節区切りは近似。辞書の全語で、断片が N 個で連結が表層に戻ることは確かめているが、区切り位置の正しさは保証しない。
- 文字数が音節数より少ない語（W は 3 音節）は、2 つ目以降の音節の `text` が空になり、区切りの `reading` も空になる。MusicXML では、空の音節を伸ばしとして書き、警告で知らせる（4.5）。音としては音節が足りないため、各ソフトでの歌われ方は未確認。
- 1 音節語の強勢は当てにならないため、既定では判定しない（`stress_monosyllables`）。
- `fixtures/public` の英語の曲は Twinkle Twinkle Little Star だけで、休符もメリスマも無い。正しい歌詞は違反 0 で整列された。英語の延ばしや休符を含む曲での確認はまだ。
- 日英混在の行で、英語の語の直後にある単独の助詞（「Heartに」の「に」）は助詞に分類された。ただし、区間の境で形態素解析の文脈が切れるため、他の組み合わせでの分類は保証しない。
- 未知語の検出の取りこぼし。辞書にないかな列は、小書き仮名の誤分割以外は検出できない（モーラ数は概ね正しい）。
- 弱起（小節線の前から始まるフレーズ）と、最大小節数による分割。分割は音符の鳴り始めの小節で決めるため、弱起の音は前のフレーズに残る。弱起で始まるフレーズは、弱起の小節から数えるため、次の分割が 1 小節早くなる。fixtures/public の曲で確かめ、必要なら規則を変える。
- capacity と long の既定値の妥当性。生成した旋律では、8 分音符以上の音符がすべて 2 モーラ分と数えられ、`max` がほぼ `typical` の 2 倍になる。4 分音符以上を long とするため、多くの音符が long になる。フェーズ 3、7 では調整していない。fixtures/public の曲と実際の曲で使ってから、`capacity.min_mora_quarters`、`long_quarters` と整列の係数（5.2）を合わせて調整する。
- フェーズ 3 の完了条件（唱歌・童謡の正しい歌詞が少ない違反で整列される）は、ふるさと（1 番、4 フレーズ）で確かめた。違反は 5 件（info の `ACCENT_CONTOUR_MISMATCH` 3 件、warn の「かのかわ」の「の」の `PARTICLE_ON_STRONG_BEAT` と、3 フレーズ目の `MORA_UNDERFLOW`）。
- ふるさとの 3 フレーズ目「ゆめはいまも めぐりて」（15 音符に 10 モーラ）で、整列した延ばしの位置が歌い方と違う。歌では 9〜11 小節の頭の 8 分音符 2 つと、12 小節の「て」を伸ばすが、整列は「も」を 11 小節の頭の 8 分音符 2 つまで伸ばし、「め」を付点 4 分音符に、「り」を 12 小節の頭に置いた。メリスマは小節の頭の短い音符の組に来やすい、という傾向をコストに入れるかを、実際の曲で使ってから決める。旋律の打ち込み自体もまだ楽譜と照合していない（`fixtures/public/SOURCES.md`）。
- 長音符で開口でない母音（イ、ウ）を避けるコスト（5.2 の当初の案）は未実装。
- 2 モーラ以上の助詞（から、まで）は、2 つ目以降のモーラが強拍に乗っても助詞としてコストを数える。
- SMF の文字コード。書き出しは決まっている（UTF-8 が既定、`encoding` で Shift_JIS）。CeVIO AI は取り込み時の既定が Shift_JIS で、OpenUtau は自動判定する。読み込み側は未定で、`melody/smf.rs` はトラック名を UTF-8 として読み、読めない部分は置き換えている。日本の DAW の SMF は Shift_JIS のことがある。
- 各 DAW（Cubase、Logic、Fender Studio Pro、Pro Tools）が、歌詞付き SMF を取り込めるか。特に Pro Tools は怪しい。
- MusicXML の各ソフト（Synthesizer V Studio 2、VOICEVOX、CeVIO AI、OpenUtau）での読み込み結果。延ばしの 3 方式、タイ、詰め込み・分割、3 連符（`<type>` なし）、単独の特殊拍、格子からずれた MIDI の吸着、日本語の `syllabic: single`（この 2 つは Synthesizer V Studio 2 で確認済み）。確認が済むまで `musicxml` は `experimental`。
- 歌詞付き SMF の各ソフトでの読み込み結果。確認が済むまで `smf-lyrics` は `experimental`。特に、歌詞 `-` と `ー` を Synthesizer V、VOICEVOX、CeVIO AI が伸ばしとして読むか（OpenUtau の `-` の扱いだけ、ソースで確かめた）と、英語の綴りの断片を MIDI の歌詞に入れたときの歌われ方。
- 日本語歌詞をかな・ローマ字のどちらで渡すと、各ソフトが正しく読むか。「っ」のローマ字（単独の音符や語末で `cl`）は仮。英語は綴りの音節断片と `syllabic` で渡しているが、語全体を渡すほうがよいソフトがあるかは未確認。
- SVP（JSON）の仕様。公式のスキーマ文書があるか。
- UtaFormatix の利用条件と、`.ufdata` の仕様の安定性。
- rmcp のバージョン変更への追従。3.x では `ServerInfo` が `ServerConfig` の別名として非推奨になった。
- MCP 側の設定ファイル（係数や解析設定の既定値）の読み込みは未実装。いまは呼び出しごとの `options` で変える。使ってみてから、置き場所と、呼び出しごとの指定との合わせ方を決める。
- check_lyrics と analyze_melody の出力は、長い曲では大きくなる（音符ごとの情報、行ごとの解析結果）。生成した 304 音符・38 フレーズの旋律で、analyze_melody は約 55 KB、全行の check_lyrics は約 105 KB の JSON だった（rmcp は structuredContent と同じ内容をテキストでも返すため、通信量はその約 2 倍）。LLM の文脈を圧迫するなら、要約の出力（解析結果を省く、違反だけを返すなど）を足す。
- export_alignment の `output_dir` は場所を制限していない（曲のフォルダに書き出せるように）。上書きは `overwrite` の明示が必要で、シンボリックリンクには書かない。LLM が意図しない場所を指す恐れが問題になれば、許可するディレクトリを設定で持つ。
- 必須フレーズは表記でだけ照合する。かな書きと漢字書きの違い（「君」と「きみ」）は見つからない扱いになる。
- Claude Code から接続しての動作確認（フェーズ 5 の完了条件）は、利用者が README の手順で行う。自動のテストは、stdio でバイナリを起動して JSON-RPC で 4 つのツールを呼ぶところまで。
- 非エンジニア向けの導入方法（ワンクリック導入の形式）の仕様確認。
- `archive` の取得元からのインストールは、macOS の実機で確かめた（v0.1.0 を `/plugin marketplace add` と `/plugin install` で入れ、`/lyricfit:write-lyrics` が動いた）。`${CLAUDE_PLUGIN_ROOT}` は `args` の中でも展開され、署名していないバイナリも Gatekeeper に止められなかった。zip の展開で実行ビットが残るかは確かめていない（`run.sh` は落ちていても動く）。Linux の実機でのインストールは未確認。
- チャット（claude.ai、デスクトップアプリ）の「マーケットプレイスを追加」では、`lyricfit` と `lyricfit-windows` の 2 件とも「検証に失敗しました」になる（理由は表示されない）。`archive` の取得元を受け付けないためと推定している（組織への同期の文書は、受け付ける取得元に `archive` を挙げていない）。チャットはプラグインのローカルの MCP サーバーを無視するので、入っても skill しか使えない。クラウドのセッション（Code タブのクラウドの環境）にはアカウントのプラグインしか届かず、使えなかった。デスクトップアプリの Code タブのローカルのセッションでは動いた。
- macOS と Windows のビルドは CI で通り、各ランナーで `initialize` に応答した。Claude Code から使えるかは、macOS では確かめた。Linux と Windows は実機で確かめる。macOS の x86_64 は Intel のランナー（`macos-15-intel`）でビルドしている。GitHub は macOS 15 のイメージの終了（2027 年秋）で Intel のランナーをやめる予定なので、その前に arm64 からのクロスビルドに移る。
- 同じマーケットプレイスに、`plugin.json` の `name` が同じプラグインを 2 つ並べてよいかは、文書に無い。両方を有効にすると、コンポーネントがぶつかる恐れがある。利用者が入れるのはどちらか一方の前提。
- マーケットプレイスの名前（`lyricfit`）は仮称に従っている。プロダクト名を決めたら、マーケットプレイスとプラグインの名前も変える。利用者は入れ直しになる。
- Windows での MCP サーバーの起動。`.mcp.json` の `command` には、`.exe` を付けたパス（`${CLAUDE_PLUGIN_ROOT}/server/lyricfit-mcp.exe`）を書いている。`.exe` を省けるか、Windows の実機で動くかは、文書に無く、未確認。
- プラグインの MCP サーバーの作業ディレクトリは、Claude Code の文書に書かれていない。skill は絶対パスで渡す前提にしている。
- README の `claude mcp add` で登録したサーバーと、プラグインのサーバーは別物として並ぶ（同じツールが 2 組見える）。どちらか一方にする運用で、いまは対処していない。
- skill の書き直しの上限（3 回）と、セクション単位での確認の大きさが、実際の曲で妥当か。使ってみてから見直す。
- プロダクト名（仮称 lyricfit）。
- 実際に使うプロジェクトの曲の、言語・ジャンル・テンポ。MIDI で書き出せる状態か。
