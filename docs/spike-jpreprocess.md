# フェーズ 0 調査: jpreprocess で読み・モーラ・アクセントを取り出す

調査日: 2026-12-09 / 対象: jpreprocess 0.17.0（`naist-jdic` feature）、jlabel 0.1.10 / プローブ: `lyricfit-core/examples/accent_probe.rs`

```sh
cargo run --release -p lyricfit-core --example accent_probe            # 既定の文
cargo run --release -p lyricfit-core --example accent_probe -- 橋 端    # 任意の文
```

## 結論

- 読み、モーラ列（種別つき）、アクセント句、アクセント型は、すべて取れる。アクセント照合（design.md 5.4）は実装できる見込み。
- 取り出しは **NJD 経路**（語単位のノード列）を使う。jlabel 経路は、句末の平板型と尾高型を区別できないため、照合用の参考に留める。
- 表層とモーラの対応は、形態素（ノード）の単位までしか取れない。漢字 1 字ごとの読みの対応は取れない。
- `naist-jdic` feature は、**ビルド時に辞書をネットワークから取得する**。実行時は通信しない。このため feature は使わず、ビルド済みの辞書をリポジトリに置いて自前で埋め込む（下の「ビルド時の辞書取得」の案 B）。実装は `lyricfit-jdic`（design.md 5.1）。

## 取り出し方

```rust
use jpreprocess::kind::JPreprocessDictionaryKind;
use jpreprocess::{JPreprocess, SystemDictionaryConfig};

let dict = SystemDictionaryConfig::Bundled(JPreprocessDictionaryKind::NaistJdic).load()?;
let jp = JPreprocess::with_dictionaries(dict, None);

let mut njd = jp.text_to_njd("橋を渡る")?;
njd.preprocess(); // 読みの確定、数字の処理、アクセント句とアクセント型の計算

for node in &njd.nodes {
    node.get_string();        // 表層（正規化後。下の注意を参照）
    node.get_pos();           // 品詞（Display で "助詞,格助詞,一般,*"）
    node.get_read();          // 読み（Option<&str>、表記どおりのカタカナ: ハ、ヘ、トウ）
    let pron = node.get_pron();
    pron.moras();             // 発音のモーラ列（&[Mora]、Display でカタカナ: ワ、エ、ー）
    pron.mora_size();
    pron.accent();            // アクセント型（句の先頭ノードのみ有効。下の注意を参照）
    node.get_chain_flag();    // Some(true) なら前のノードと同じアクセント句
}
```

### アクセント句の組み立て

- `get_chain_flag() == Some(true)` のノードは、直前のノードと同じアクセント句に続く。`None` と `Some(false)` は句の始まり。
- 句のアクセント型は、**句の先頭ノードの `get_pron().accent()`** に入る（`jpreprocess-njd` の `open_jtalk/accent_type.rs` で、結合後の型を先頭ノードに書き戻している）。先頭以外のノードの `accent()` は辞書の値の残りで、意味を持たない（例: 「箸で」の「で」が 1）。
- アクセント型 n は、東京式で「n モーラ目の直後で下がる」。0 は平板型。句の高低パターンは、型から計算する（プローブの `hl_pattern`）。
- `mora_size() == 0` のノード（記号、読めない文字。発音は読点「、」）はポーズで、句に数えない。

### モーラ種別

`Mora` は `pub mora_enum: MoraEnum` と `pub is_voiced: bool` を持つ。`MoraEnum` で、design.md 5.1 の種別がそのまま区別できる。

| 種別 | 例 | `MoraEnum` |
|---|---|---|
| 拗音（1 モーラ） | キョ、リュ | `Kyo`、`Ryu` |
| 外来語の小書き母音（1 モーラ） | ファ、ティ | `Fa`、`Thi` |
| 促音 | ッ | `Xtsu` |
| 撥音 | ン | `N` |
| 長音 | ー（トウ→ト・ー も含む） | `Long` |
| 読点（ポーズ） | 、 | `Touten` |

`is_voiced == false` は母音の無声化（「し」「ます」の「す」）。モーラ数には影響しない。

## 対象文の結果

NJD 経路で組んだアクセント句。2 経路（NJD と jlabel）の句数、モーラ数、型は、平板型の表し方を揃えると、すべての文で一致した。

| 文 | アクセント句 | 発音のモーラ | 型 | 高低 |
|---|---|---|---|---|
| 雨が降る | 雨+が / 降る | ア・メ・ガ / フ・ル | 1 / 1 | HLL / HL |
| 飴をなめる | 飴+を / なめる | ア・メ・ヲ / ナ・メ・ル | 0 / 2 | LHH / LHL |
| 橋を渡る | 橋+を / 渡る | ハ・シ・ヲ / ワ・タ・ル | 2 / 0 | LHL / LHH |
| 箸で食べる | 箸+で / 食べる | ハ・シ・デ / タ・ベ・ル | 1 / 2 | HLL / LHL |
| ありがとう | ありがとう | ア・リ・ガ・ト・ー | 2 | LHLLL |
| 今日はいい天気 | 今日+は / いい / 天気 | キョ・ー・ワ / イ・イ / テ・ン・キ | 1 / 1 / 1 | HLL / HL / HLL |

- 雨（1）と飴（0）、橋（2）と箸（1）は、型が違う。端（0）と橋（2）も区別される。
- 「橋を」は句末の助詞で下がる（LHL）。核は助詞をまたいで保たれる。
- 「今日は」の「は」は、読み `ハ`、発音 `ワ`。「学校へ」の「へ」は `ヘ` / `エ`。「ありがとう」「学校」の「う」は発音で長音 `ー` になる。

## 注意点（フェーズ 2 以降に効くもの）

- **入力の正規化で表層が変わる。** `text_to_njd` は内部で全角化する（`Hello` → `Ｈｅｌｌｏ`、`ABC` → `ＡＢＣ`）。数字は漢数字の読みになり、表層も変わる（`3時` → `三` + `時`）。元の文字列の位置との対応は返らない。
- **英字は片仮名の読みになる**（`Hello` → ハロー、`ｗｗｗ` → ダブリュー×3）。日英混在の行は、jpreprocess に渡す前に、英語の語を切り出す必要がある。
- **読めない文字は黙って読点になる。** 辞書にない漢字（`𠮷`）は、品詞「記号」、発音「、」、モーラ数 0 になる。警告は出ない。
- **辞書にないかな列は、誤って分割される。** `ぴえん` → `ぴ` + `えん`、`ほげらっちょ` → `ほ` + `げ` + `らっち` + `ょ`。単独の小書き `ょ` が 1 モーラ（`Xyo`）になる。モーラ数は概ね正しいが、拗音の結合が崩れることがある。
- 解析は速い。辞書の読み込みが約 1 ms、10 文の解析が約 1.3 ms（release）。

## 取れない情報と代替案

| 取れないもの | 代替案 |
|---|---|
| 漢字 1 字ごとの読み（「天気」の「天」=テン） | 形態素単位で扱う。AlignedScore では、語の最初の音符に表層、残りを `hold` 相当にする。必要なら、送り仮名のかな一致で分割する |
| 元の入力文字列での位置 | 正規化前後の対応を自前で持つ。または、ノードの表層を正規化後の入力に順に当てて位置を求める |
| 未知語の明示的な印 | 「品詞が記号で、入力が記号でない」「モーラ数 0」を未知語として `UNKNOWN_WORD` を出す。辞書にないかな列の誤分割は検出しにくい。かなだけの語は、jpreprocess を通さずに、かなから直接モーラ化する方法も検討する |
| jlabel 経路での平板型と尾高型の区別 | NJD 経路を使う。jlabel（OpenJTalk の jpcommon）は平板型を `accent_position = mora_count` で表すため、句末で下がる尾高型と同じ値になる |
| 歌唱でのアクセントの扱い | 対象外。design.md 5.4 のとおり、重みを小さくした警告に留める |

## ビルド時間とバイナリサイズ

計測環境: Linux x86_64、6 コア、rustc 1.99.1。`cargo fetch` で crate の取得を済ませ、`cargo clean` の後に計測した。

| 項目 | 値 |
|---|---|
| cold build（debug、`cargo build -p lyricfit-core --example accent_probe`） | 53.7 秒 |
| cold build（release） | 75 秒 |
| 上のうち、辞書のダウンロード（16.5 MB の tar.gz） | 約 0.9 秒（この回線での参考値） |
| debug build の後の、初回の `cargo clippy --workspace --all-targets`（全依存の check と、辞書の再取得を含む） | 44.6 秒 |
| 実行ファイル（release） | 48 MB |
| 実行ファイル（debug） | 98 MB |
| 埋め込まれる辞書データ（展開後） | 43 MB（`dict.words` 16 MB、`dict.trie` 11 MB、`dict.vals` 7.9 MB など） |

- 辞書は `include_bytes!` で実行ファイルに埋め込まれる（`jpreprocess-naist-jdic` の `src/lindera.rs`）。実行ファイルのサイズのほとんどは辞書。
- build script は、ビルドの種類（debug、release、clippy の check）ごとに別々に動き、そのたびに辞書を取得し直す（`target/*/build/jpreprocess-naist-jdic-*/out/naist-jdic` が種類ごとにできることで確認）。一度ビルドした種類では再取得しない。
- jpreprocess を dev-dependencies に入れているため、`target/` を消した後の `cargo clippy` と `cargo test` も、ネットワークと辞書のビルドを必要とする。

## ビルド時の辞書取得

`jpreprocess-naist-jdic` の `build.rs` は、ビルド時に次を行う。環境変数などで取得先を変える手段はない（`DOCS_RS` のときだけ取得を省く）。

1. GitHub Releases から、ビルド済みの辞書（`naist-jdic-jpreprocess.tar.gz`）を reqwest でダウンロードする。
2. 失敗したら、辞書のソース（`jpreprocess/naist-jdic` の tag アーカイブ）をダウンロードしてビルドする。

実行時には通信しないので、「ユーザーの MIDI と歌詞を外部に送らない」には反しない。一方で、CLAUDE.md の「辞書をネットワークから取得する処理をしない」と、オフラインでのビルドに引っかかる。選択肢は次のとおりで、**案 B を採る**。置き方の詳細はフェーズ 2 で決める。

| 案 | 内容 | 利点 | 欠点 |
|---|---|---|---|
| A | `naist-jdic` feature をそのまま使う | 手間がない。単一バイナリ | ビルドにネットワークが要る。取得元に依存する |
| B | ビルド済み辞書をリポジトリ（または Git LFS）に置き、自前の crate で `include_bytes!` して `lindera_dictionary` の `Dictionary` を組み立てる（`jpreprocess-naist-jdic` の `src/lindera.rs` と同じ形） | オフラインでビルドできる。単一バイナリ | リポジトリが 16 MB（圧縮）〜43 MB 増える。jpreprocess の更新時に辞書の互換性を自分で保つ |
| C | 辞書を実行ファイルの外に置き、`SystemDictionaryConfig::File(path)` で読む | 実行ファイルが小さい | 単一バイナリでなくなる。配布時に辞書の置き場所が要る |

## ライセンス

- jpreprocess: BSD-3-Clause。OpenJTalk（名古屋工業大学、修正 BSD）と Lindera（MIT）のコードを含む。
- 辞書（`jpreprocess-naist-jdic`、BSD-3-Clause）: NAIST-jdic（奈良先端科学技術大学院大学、修正 BSD）、UniDic（The UniDic Consortium、修正 BSD）、OpenJTalk、Lindera のデータを含む。`NOTICE.txt` の著作権表示を、配布物に含める必要がある。
- 配布時の表記方法（NOTICE ファイル、`--licenses` 出力など）は、フェーズ 8 で決める。
