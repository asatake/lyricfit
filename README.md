# lyricfit（仮称）

曲先（メロディ先行）の作詞を支援する、ローカル完結の MCP サーバー。DAW から書き出した標準 MIDI ファイル（SMF）のボーカルメロディに、歌詞（日本語・英語）が無理なく乗るかを、決定論的に検証・整列する。歌詞を書くのは MCP クライアント側の LLM で、このサーバーはモーラ数・音節数・アクセント・音符との対応を数える。

ネットワークには出ない。MIDI と歌詞は外部に送らない。

設計の詳細は [docs/design.md](docs/design.md)。

## インストール

Claude Code のプラグインとして入れる。Rust などの開発環境は要らない。Claude Code の中で、次を打つ。

```
/plugin marketplace add asatake/lyricfit
/plugin install lyricfit@lyricfit
```

- Windows では `lyricfit` の代わりに `lyricfit-windows@lyricfit` を入れる。
- 使える場所: Claude Code の CLI と IDE 拡張、デスクトップアプリの Code タブのローカルのセッション。MCP サーバーを手元のパソコンで起動するため、チャット（claude.ai、デスクトップアプリのチャット）とクラウドのセッション（claude.ai/code、Code タブのクラウドの環境）では使えない。
- 対応: macOS（Apple シリコン、Intel）、Linux（x86_64）、Windows（x86_64）。
- 更新: `/plugin marketplace update lyricfit` の後に、`/plugin` から更新する。
- Claude Code の中で `/lyricfit:write-lyrics /絶対パス/vocal.mid` と打つと、作詞を始める。
- インストール時に「プラグインはコードを実行できる」と警告が出る。lyricfit の MCP サーバーは、ネットワークに出ない。

以下は、ソースからビルドして使う場合の手順。

## ビルド

Rust（stable）が必要。辞書はリポジトリに含まれ、ビルド時にネットワークは使わない。

```sh
cargo build --release -p lyricfit-mcp
```

実行ファイルは `target/release/lyricfit-mcp`（stdio で動く MCP サーバー）。

## Claude Code に登録する

```sh
claude mcp add --transport stdio --scope user lyricfit -- /絶対パス/target/release/lyricfit-mcp
```

- `--` の後ろがサーバーの起動コマンド。パスは絶対パスで書く。
- `--scope` は `user`（全プロジェクト）、`local`（このプロジェクトだけ、既定）、`project`（`.mcp.json` に書いて共有）から選ぶ。
- 確認: `claude mcp list`、または Claude Code の中で `/mcp`。外すときは `claude mcp remove lyricfit`。
- 相対パスの `midi_path` と `output_dir` は、サーバーの作業ディレクトリ（Claude Code を起動したディレクトリ）を基準に解決される。絶対パスで渡すのが確実。

## プラグインとして使う

MCP サーバーと作詞の skill を、Claude Code のプラグインとしてまとめて読み込める。上の `claude mcp add` の代わりに使う（両方を登録すると、同じツールが 2 組見える）。

```sh
cargo build --release -p lyricfit-mcp
install -D target/release/lyricfit-mcp plugin/server/linux-x86_64/lyricfit-mcp
claude --plugin-dir ./plugin
```

- 実行ファイルは `plugin/server/<OS>-<CPU>/lyricfit-mcp` に置く。`<OS>-<CPU>` は `darwin-arm64`、`darwin-x86_64`、`linux-x86_64` のどれか。`plugin/server/run.sh` が、OS と CPU を見てどれを起動するかを選ぶ。
- `plugin/server/` の下のディレクトリはコミットしない。ビルドし直したら、コピーもし直す。
- Claude Code の中で `/lyricfit:write-lyrics /絶対パス/vocal.mid` と打つと、作詞を始める。「この MIDI に歌詞を付けたい」と頼んでも呼ばれる。
- skill は、聞き取り、フレーズの確認、イメージのメモ、フィット、`check_lyrics` での確認と書き直し（セクションごとに 3 回まで）、書き出しの順に進める。手順は `plugin/skills/write-lyrics/SKILL.md`。
- 確認: Claude Code の中で `/mcp` に、プラグインの lyricfit のサーバーが出る。
- 使ってみて歌いにくかった箇所は、`docs/usage-notes-template.md` を `fixtures/private/notes/` に写して書く（コミットしない）。

## ツール

| ツール | 役割 |
|---|---|
| `analyze_melody` | SMF を解析し、フレーズ（音符、拍の強弱、入るモーラ数の目安）に分ける |
| `check_lyrics` | 歌詞の行をフレーズの音符に整列し、違反（位置、理由コード、日本語のメッセージ）を返す。`must_include` で入れたい言葉も確かめる |
| `list_export_formats` | 書き出せる形式（`json`、`csv`、`text`、`musicxml`、`smf-lyrics`）と、形式ごとのオプション |
| `export_alignment` | check_lyrics と同じ入力で整列し、指定の形式でファイルに書き出す。既存のファイルは `overwrite: true` でないと上書きしない |

使い方の流れ:

1. `analyze_melody` に `midi_path` を渡し、フレーズの id と入るモーラ数の目安を得る。
2. LLM が、フレーズごとに歌詞の行を書く。
3. `check_lyrics` に `midi_path` と `lines`（`{ "phrase": 0, "text": "…" }`）を渡し、違反を直して呼び直す。
4. `list_export_formats` で形式を選び、`export_alignment` で書き出す。

入出力の詳細は design.md の 4 章。

## 開発

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

リリースは、`plugin/.claude-plugin/plugin.json` と `Cargo.toml` の版を上げてから、`v<版>` の tag を push する。CI が各 OS 向けにビルドして GitHub Release に zip を置き、`.claude-plugin/marketplace.json` を新しい版に向ける PR を作る。その PR をマージすると利用者に届く。詳細は design.md のフェーズ 8。

## ライセンス

MIT と Apache-2.0 のデュアルライセンス（`MIT OR Apache-2.0`）。全文は [LICENSE-MIT](LICENSE-MIT) と [LICENSE-APACHE](LICENSE-APACHE)。

埋め込んでいる辞書は、それぞれのライセンスに従う。

- naist-jdic: [lyricfit-jdic/NOTICE.txt](lyricfit-jdic/NOTICE.txt)
- CMUdict: [lyricfit-core/dict/cmudict/LICENSE](lyricfit-core/dict/cmudict/LICENSE)
