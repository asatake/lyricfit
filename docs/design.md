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

### 3.1 Melody（analyze_melody の出力）案

```json
{
  "ppq": 480,
  "tempo": [{ "tick": 0, "bpm": 120.0 }],
  "time_signatures": [{ "tick": 0, "num": 4, "den": 4 }],
  "phrases": [
    {
      "id": 0,
      "bar": 1,
      "start_tick": 0,
      "end_tick": 1920,
      "notes": [
        { "idx": 0, "tick": 0, "dur": 240, "pitch": 67,
          "beat": "strong", "long": false, "high": false }
      ],
      "capacity": { "min": 6, "typical": 8, "max": 11 }
    }
  ]
}
```

- `beat`: 拍子記号から求めた強拍（strong / medium / weak）。
- `long`: 長音符かどうか（しきい値は設定）。`high`: フレーズ内で相対的に高い音か。
- `capacity`: そのフレーズに入るモーラ数の目安。`typical` は音符数、`min` は音符の結合（メリスマ）を最大に使った場合、`max` は短い音符への詰め込みを最大に使った場合。数値の求め方は実装時に詰める。
- 複数声部や重なった音符があるときは、単旋律に落とす規則（最高音を取る、など）を設定可能にする。

### 3.2 フレーズ分割

- 休符が設定値（既定は 4 分音符相当）以上続く位置、または小節線でフレーズを区切る。
- 区切りの閾値は引数で変えられるようにする。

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
      "phrase": 0, "idx": 0, "tick": 0, "dur": 240, "pitch": 67,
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

- `kind`: `normal`（新しい歌詞単位を歌う）、`hold`（前の歌詞を伸ばす。メリスマや長音）、`split_continuation`（分割した音符の後半）、`rest`。
- `surface`（表記）と `reading`（読み）の両方を持つ。形式によって、表記、かな、ローマ字のどれが必要かが違うため。
- 英語は音節ごとに分割した文字列を `reading` に入れ、`syllabic`（`single` / `begin` / `middle` / `end`）で語内の位置を示す。MusicXML などで必要になる。
- 詰め込みや分割でリズムが変わった箇所は `warnings` に残す。Exporter は、形式が表現できない情報を、黙って捨てずに `warnings` で返す。

## 4. MCP ツール

### 4.1 analyze_melody

- 入力: `midi_path`、`track`（番号または名前。省略時は音符数が最も多いトラックなど。選び方は実装時に決める）、フレーズ分割の設定。
- 出力: 3.1 の Melody。

### 4.2 check_lyrics

- 入力
  - `melody`: analyze_melody の出力、またはその参照。
  - `lines`: フレーズごとの歌詞テキスト。
  - `language`: `ja` / `en`（行ごとの指定、日英混在も許す）。
  - `must_include`: 必須フレーズの配列。例: `{ "text": "...", "section": "chorus", "line": 0 }`。
  - `options`: 整列の許容設定（`allow_pack`: 1 音符に複数モーラを詰める、`allow_split`: 音符を分割する）、コスト係数の上書きなど。
- 出力
  - 行ごとの解析結果（読み、モーラ列、アクセント）。
  - 整列結果（音符ごとの割り当て）。
  - `violations`: 違反の配列（5.3 の形式）。
  - `total_cost` と項目別の内訳。

### 4.3 export_alignment

- 入力: `result`（check_lyrics の結果から作った AlignedScore）、`format`（出力形式の ID。一覧は 4.4）、`options`（形式ごとの設定）、`output_dir`。
- 出力: 書き出したファイルのパスの一覧と、`warnings`。
- 出力形式は、Exporter を実装して登録するだけで足せる構造にする（4.5）。個別の形式は、フェーズ 7 で足す。

### 4.4 list_export_formats

- 入力: なし。
- 出力: 形式ごとに `id`、`display_name`、`extensions`、`capabilities`、`options`（JSON スキーマ）、`status`（`stable` / `experimental`）。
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

pub struct ExporterRegistry { /* id -> Box<dyn Exporter> */ }
```

- `capabilities` の例: `per_note_lyrics`、`hold_notation`、`syllabic`、`tempo_map`、`multi_track`、`phonemes`。形式が表現できない情報は、`ExportReport` の `warnings` に出す。
- 形式固有の処理は `lyricfit-core/src/export/<id>.rs` に閉じ込める。
- 最初に入れるのは、仕組みと、`json`、`csv`、`text` の 3 形式。歌声合成ソフト向けの形式は、フェーズ 7 で足す。未実装の形式は、一覧に出さない。

## 5. 検証ロジック

### 5.1 日本語の読みとモーラ

- 読みとアクセントは jpreprocess で取る。
- 辞書（naist-jdic のビルド済みデータ）はリポジトリに置き、自前で実行ファイルに埋め込む（`docs/spike-jpreprocess.md` の案 B）。`naist-jdic` feature は使わない。この feature はビルド時に辞書をネットワークから取得するため、オフラインでビルドできず、取得元にも依存するから。
- モーラの数え方
  - 拗音（ゃゅょ）は直前の仮名と合わせて 1 モーラ。
  - 外来語の小書き母音（ァィゥェォ）も直前と合わせて 1 モーラ（例: ファ、ティ）。
  - 促音（っ）、撥音（ん）、長音（ー）は、それぞれ 1 モーラ。
  - 特殊拍（っ、ん、ー）は、種別を持たせておく。歌唱では、独立した音符を持つ場合と、前の音に含まれる場合があるため、整列のコストで扱う。
- 漢字、数字、英字が混ざった語の読みは、解析結果をそのまま使い、読めない語は警告する。
- モーラ数は、発音（`get_pron()`）のモーラ列で数える。種別は jpreprocess の `MoraEnum` で区別できる（拗音、外来語の小書き母音は 1 モーラ、促音 `Xtsu`、撥音 `N`、長音 `Long`）。表記の読み（`get_read()`、「は」「へ」「とう」）は表示用に別に持つ。
- 表層とモーラの対応は、形態素の単位までしか取れない（漢字 1 字ごとの読みは取れない）。

### 5.2 整列（動的計画法）

音符列とモーラ列を対応づける最小コストの割り当てを求める。

- 状態: (消費した音符数 i, 消費したモーラ数 j)。
- 遷移
  - 1 音符 : 1 モーラ（基本、コスト 0）
  - 1 音符 : 2 モーラ（詰め込み、`allow_pack` のときだけ）
  - 2 音符 : 1 モーラ（メリスマ、前のモーラを伸ばす）
  - 1 音符を 2 つに分割して 2 モーラを乗せる（`allow_split` のときだけ。リズムの変更が起きるので、結果に明示する）
- コスト項目の例（係数は設定ファイルで調整できるようにする）
  - 詰め込み、分割、メリスマの使用
  - 強拍に助詞（は、を、が など）や特殊拍が来る
  - 長音符に閉音節（っ、ん で終わる音）が来る。母音が開口でない
  - 語の途中でフレーズが切れる
  - アクセントとメロディの上下の食い違い（5.4）
  - 未使用の音符、余ったモーラ（これは大きなコストにする）

係数の初期値は仮置きで構わない。評価データで調整する（8 章）。

### 5.3 違反の出力形式（案）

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

コード案: `MORA_OVERFLOW`、`MORA_UNDERFLOW`、`PARTICLE_ON_STRONG_BEAT`、`CLOSED_SYLLABLE_ON_LONG_NOTE`、`WORD_SPLIT_ACROSS_PHRASE`、`ACCENT_CONTOUR_MISMATCH`、`PACK_USED`、`SPLIT_USED`、`UNKNOWN_WORD`、`MISSING_REQUIRED_PHRASE`、`ENGLISH_STRESS_MISMATCH`。

LLM が直しやすいよう、必ず位置（フレーズ、音符、モーラ）と、直し方のヒントを日本語で添える。

### 5.4 アクセントとメロディの照合

- 日本語のアクセント句ごとに高低の型を求め、隣り合う音符の音高の上下と比べる。
- 歌唱ではアクセントが無視されることも多いので、重みは小さくし、警告にとどめる。
- アクセント情報は、jpreprocess の NJD ノード列から取る（`docs/spike-jpreprocess.md`）。`chain_flag` でアクセント句を組み、句の先頭ノードの `accent()` を句のアクセント型とする。高低パターンは型から計算する。
- jlabel（フルコンテキストラベル）からは取らない。句末の平板型と尾高型を区別できないため。

### 5.5 英語

- CMUdict を埋め込んで、音節数と語の強勢を得る。
- 強勢のある音節は強拍に合わせたい。コストとして扱う。
- 辞書にない語は、母音の数による推定音節数にフォールバックして、警告を出す。
- 日英混在の行は、語単位で言語を切り替える。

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
- rmcp: https://docs.rs/crate/rmcp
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

- MIDI の歌詞は、歌詞メタイベント（FF 05）で入れる。ただし、MuseScore から出した MIDI を Synthesizer V に取り込んだとき、パート名が歌詞の先頭として解釈されて、歌詞が 1 音ずれた報告がある（https://musescore.org/en/node/377453 。原因はフォーラムの投稿者も未確認）。トラック名などのテキストイベントを出さないオプションを用意する。
- UtaFormatix は、多くの歌声合成ソフトの形式を相互に変換でき、内部形式 `.ufdata`（JSON）を公開している（https://github.com/sdercolin/utaformatix3 、https://github.com/sdercolin/utaformatix-data ）。`.ufdata` を出せれば、UST、USTX、SVP、VPR、VSQX、CCS などへの変換経路になる。ただし、歌詞や音素の表現は形式ごとに統一された規格がない。
- 実装の優先順位の案: 1. MusicXML、2. 歌詞付き SMF、3. UST / USTX、4. ufdata、5. SVP（スキーマを調べてから）。

上の調査は検索結果にもとづく。バージョンや API は、実装時に必ず再確認すること。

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

- 歌詞を書くための skill（ストーリーの聞き取り、意味のドラフト、フィットの二段階、違反を受けた書き直し、最大 3 回）。
- MCP サーバーと skill を、Claude Code のプラグインにまとめる。
- 実際のプロジェクトの曲で使ってみて、歌いにくかった箇所のメモを残す（8 章）。

### フェーズ 7: 歌声合成ソフト向けの出力形式

- Exporter（4.5）を、6.1 の優先順位で足していく。MusicXML、歌詞付き SMF、UST / USTX、ufdata、SVP の順。
- 各 Exporter は、`capabilities` を宣言し、表現できない情報は `warnings` で返す。
- 日本語歌詞をかなとローマ字のどちらで渡すか、英語の音節分割をどう渡すかは、`options` にする。
- 検証: 著作権切れの曲の整列結果を、各形式で書き出す。ユーザーが Synthesizer V、VOICEVOX、CeVIO AI などで開いて確認する。確認項目の表（形式 × ソフト × 結果）を `docs/export-checklist.md` に作り、結果を記録する。
- 各 DAW が歌詞付き SMF を取り込めるかの確認も、ユーザーが手動で行う。

### フェーズ 8: 配布

- OS ごとのビルド、配布方法（GitHub Releases、デスクトップ向けの導入形式）を決める。

## 8. 評価の方針

自作曲にはまだ完成した歌詞がないため、次の 2 段階で評価する。

1. 著作権が切れた曲（唱歌・童謡・伝承曲）で、整列の正しさと、壊した歌詞での違反検出を確かめる。権利状況は 1 曲ずつ確認し、`fixtures/public/SOURCES.md` に出典を書く。
2. 実際に使うプロジェクトの曲で歌詞を作り、実際に歌って（または歌声合成で）歌いにくい箇所をメモする。そのメモをもとに、コスト関数の係数を調整する。MIDI は `fixtures/private/` に置き、コミットしない。

## 9. 未確定事項とリスク

- 辞書をリポジトリに置く形（5.1）の詳細。圧縮したまま置いて build.rs で展開するか、展開済みで置くか。Git LFS を使うか。jpreprocess を更新したときに、辞書の互換性をどう確かめるか。フェーズ 2 で決める。
- 辞書を埋め込むと、実行ファイルは release で約 48 MB になる（Linux で計測）。Windows・macOS でのビルドは未確認。
- jpreprocess に渡す前の入力の扱い。入力は全角化され、数字は漢数字になるため、元の文字列の位置との対応を自前で持つ必要がある。英字は片仮名の読みになるため、日英混在の行は先に英語の語を切り出す。
- 未知語の検出。辞書にない漢字は警告なしに読点（モーラ数 0）になり、辞書にないかな列は誤って分割される。`UNKNOWN_WORD` の判定方法をフェーズ 2 で決める。
- midly で歌詞メタイベントを読み書きできるか（歌詞付き SMF の書き出しに必要）。
- 各 DAW（Cubase、Logic、Fender Studio Pro、Pro Tools）が、歌詞付き SMF を取り込めるか。特に Pro Tools は怪しい。
- MusicXML で、詰め込み、分割によるリズム変更と、延ばし（hold）をどう表現するか。ソフトごとの読み込み結果（Synthesizer V Studio 2、VOICEVOX、CeVIO AI）の確認。
- 歌詞付き SMF で、トラック名などのテキストイベントが歌詞に混ざらないようにする方法。
- 日本語歌詞をかな・ローマ字のどちらで渡すと、各ソフトが正しく読むか。英語の音節分割の渡し方。
- SVP（JSON）の仕様。公式のスキーマ文書があるか。
- UtaFormatix の利用条件と、`.ufdata` の仕様の安定性。
- 辞書（naist-jdic、CMUdict）のライセンスの扱い。配布時に表記が必要か確認する。
- rmcp のバージョン変更への追従。
- 非エンジニア向けの導入方法（ワンクリック導入の形式）の仕様確認。
- プロダクト名（仮称 lyricfit）。
- 実際に使うプロジェクトの曲の、言語・ジャンル・テンポ。MIDI で書き出せる状態か。
