# CLAUDE.md

## このプロジェクトについて

曲先（メロディ先行）の作詞を支援する、ローカル完結の MCP サーバー（Rust 製の単一バイナリ）。

DAW から書き出した MIDI（SMF）のボーカルメロディを解析し、歌詞（日本語・英語）が音符に無理なく乗るかを、決定論的に検証・整列する。歌詞そのものの生成は MCP クライアント側の LLM が行う。このリポジトリが担うのは「LLM に数えさせてはいけない部分」（モーラ数、音節数、アクセント、音符との対応）である。

- 設計の詳細: `docs/design.md`
- 作業の進め方と各フェーズのプロンプト: `docs/prompts.md`
- 仮称は `lyricfit`。名前が決まったら全体を置換する

## 設計原則（必ず守る）

1. モーラ数・音節数・アクセントの判定はコードで行う。LLM の出力を信用して数えない。
2. 完全ローカルで動かす。ネットワーク通信をしない。ユーザーの MIDI と歌詞を外部に送らない。
3. 入力は標準 MIDI ファイル（SMF）に統一する。DAW 固有の形式には対応しない。
4. 検証結果は、LLM が直しやすい形（位置、理由コード、日本語メッセージ）で構造化して返す。
5. 判定ルールとコスト関数の係数は設定で変えられるようにする。コードに直書きしない。
6. 対応言語は日本語と英語。日本語を先に完成させ、英語は同じ trait の別実装として足す。
7. 小さく作り、各フェーズで動くものを残す。先回りした大きな設計をしない。
8. 出力形式だけは、仕組み（`Exporter` trait とレジストリ、`list_export_formats`）を最初から入れる。個別の形式（歌声合成ソフト向けなど）は後から足す。形式固有の処理を、整列のロジックに混ぜない。整列の結果は、形式に依存しない `AlignedScore`（design.md 3.3）にまとめる。

## 技術スタック

- Rust（stable の最新）、Cargo workspace
- crate 構成
  - `lyricfit-core`: SMF 解析、言語処理（モーラ、音節、アクセント）、整列（動的計画法）、検証
  - `lyricfit-mcp`: MCP サーバー（bin）。core を呼ぶだけの薄い層にする
  - `lyricfit-jdic`: 同梱した naist-jdic（ビルド済み）を展開して埋め込むだけの crate
- `plugin/`: Claude Code のプラグイン（MCP サーバーの設定と、作詞の skill）。開発中は、バイナリを `plugin/server/<OS>-<CPU>/` に手でコピーし、コミットしない。配布は GitHub Releases の zip（design.md フェーズ 8）
- 採用候補の依存。バージョンと API は、使う前に Context7 などで最新を確認すること
  - `midly`: SMF の読み書き
  - `jpreprocess`: 日本語の読みとアクセント（OpenJTalk の Rust 実装）。`naist-jdic` feature は使わない（ビルド時に辞書をネットワークから取得するため）。ビルド済みの辞書を `lyricfit-jdic` に置いて埋め込む（design.md 5.1）。辞書との互換のため版を固定している
  - `rmcp`: 公式の Rust MCP SDK（server、transport-io、macros）
  - `serde`、`serde_json`、`schemars`、`thiserror`。`anyhow` は bin でのみ使う
  - 英語は CMUdict を自前のパーサーで埋め込む。既存 crate は更新が古いため、使わない。辞書は無加工のまま `lyricfit-core/dict/cmudict/` に置いている（由来とライセンスは同ディレクトリの `SOURCE.md`、`LICENSE`）

## コマンド

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p lyricfit-mcp   # stdio で MCP サーバーを起動
claude plugin validate ./plugin --strict   # プラグインの検証（plugin/ を変えたとき）
```

変更を終えるたびに、上の fmt、clippy、test を通すこと。

## コーディング規約

- core では `unwrap`、`expect`、`panic!` を使わない。エラーは `thiserror` の型で返す。
- 公開する型には `Serialize`、`Deserialize`、`JsonSchema` を付け、MCP のスキーマと一致させる。
- 言語ごとの処理は `LanguageAnalyzer` trait の背後に置く。
- 時間は tick（SMF の PPQ 基準）で持つ。秒への変換は境界でのみ行う。
- コメント、ドキュメント、ユーザー向けのエラーメッセージは日本語。識別子は英語。
- テストは各モジュールに単体テストを書く。フレーズ、整列、検証をまたぐものは `tests/` に結合テストを置く。期待値はスナップショット（insta）でもよい。

## テストデータの扱い

- `fixtures/public/`: 著作権が切れた曲（唱歌、童謡、伝承曲など）の MIDI と歌詞。コミットしてよい。出典と権利状況を `fixtures/public/SOURCES.md` に書く。権利が不明なものは入れない。
- `fixtures/private/`: ユーザーの制作中の曲。**絶対にコミットしない**。`.gitignore` に入っていることを最初に確認する。テストは、このディレクトリが空でも通ること。

## 作業の進め方

- 依存を追加する前と、外部 crate の API を使う前に、最新のドキュメントを確認する。`rmcp` は破壊的変更が多く、`jpreprocess` はアクセント API の文書が薄い。
- 仕様が曖昧なときは、推測で進めずに選択肢を示して質問する。
- 1 つの変更は 1 つの目的にする。コミットは小さくする。
- `docs/design.md` の「開発フェーズ」の順に進める。次のフェーズに先走らない。
- 判断や発見があったら `docs/design.md` の該当箇所を更新する。決まったことは「未確定事項」から消す。

## やらないこと

- MCP サーバーの中から LLM の API を呼ぶ（歌詞生成はクライアント側の LLM の仕事）
- DAW 固有の連携の作り込み（入力は SMF、出力は `Exporter` 経由の汎用形式と歌声合成ソフト向けの形式で足りる）
- GUI の実装
- 辞書や楽曲データをネットワークから取得する処理

## 未確定事項

`docs/design.md` の「未確定事項とリスク」を参照する。決まったら、ここと design.md の両方を更新する。
