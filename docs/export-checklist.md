# 書き出し形式の確認表

歌声合成ソフトで、lyricfit の書き出しを開いて確かめた結果を記録する。形式の既定値（`status`、オプションの既定）は、この表の結果で決める。

## サンプルの作り方

```sh
cargo run -p lyricfit-core --example export_samples -- <出力先のディレクトリ>
```

`fixtures/public` の曲（ふるさと、Twinkle Twinkle Little Star）を整列し、形式とオプションの組ごとにファイルを書き出す。ファイル名は `<曲>-<japanese>-<hold>.musicxml`（英語の曲は `<曲>-<hold>.musicxml`）。歌詞付き SMF は `<曲>-<japanese>-<hold>.mid`（英語の曲は `<曲>-<hold>.mid`）で、`hold` は `dash`、`long_vowel`、`none`。ふるさとには Shift_JIS の `furusato-hiragana-dash-sjis.mid` も書く。

## 記入のしかた

- 結果は `OK`、`NG`、`一部`、`未確認` のどれかと、短いメモ。
- ソフトの版を「ソフトの版」の表に書く。版が変わったら、確認し直した行に日付を付ける。

## ソフトの版

| ソフト | 版 | 確認日 |
|---|---|---|
| Synthesizer V Studio 2 | | |
| VOICEVOX | | |
| CeVIO AI | | |
| OpenUtau | | |

OpenUtau は、調査（design.md 6.1）では MusicXML の取り込みが挙がっていない。まず「開けるか」を確かめ、開けなければ以降の行は空のままにする。

## MusicXML（`musicxml`）

| 確認項目 | 見るファイル | 見るところ | Synthesizer V Studio 2 | VOICEVOX | CeVIO AI | OpenUtau |
|---|---|---|---|---|---|---|
| 開けるか | `furusato-hiragana-extend` | 取り込みでエラーや警告が出ないか | | | | |
| 歌詞のずれ | `furusato-hiragana-extend` | 1 音符 1 モーラで、歌詞が音符とずれていないか | | | | |
| テンポ・拍子 | `furusato-hiragana-extend` | 3/4 拍子、4 分音符 = 80 になるか | | | | |
| 延ばし（extend） | `furusato-hiragana-extend` | 3 フレーズ目の延ばしの音符が、前の音を伸ばして歌われるか（「la」などが入らないか）。延ばしの位置が実際の歌い方と違うのは整列の結果で、取り込みの問題ではない（design.md 9 章） | | | | |
| 延ばし（dash） | `furusato-hiragana-dash` | 同上。歌詞「-」が延ばしとして解釈されるか | | | | |
| 延ばし（long_vowel） | `furusato-hiragana-long_vowel` | 同上。歌詞「ー」が延ばしとして解釈されるか | | | | |
| ひらがな | `furusato-hiragana-extend` | 正しく読まれるか | | | | |
| カタカナ | `furusato-katakana-extend` | 正しく読まれるか | | | | |
| ローマ字 | `furusato-romaji-extend` | 正しく読まれるか（`shi`、`tsu` など） | | | | |
| 日本語の syllabic | `furusato-hiragana-extend` | すべて `single` で書く。かなが 1 音符に 1 つずつ乗るか（以前の `begin`／`end` では、語全体が先頭の音符にまとまった） | OK（実際の曲で、かなが音符ごとに分かれた。`begin`／`end` では語が先頭の音符にまとまった） | | | |
| 英語の音節 | `twinkle-extend` | 音節の断片（`Twin`、`kle`）と `syllabic` で、語として正しく歌われるか | | | | |
| 英語の長い音符 | `twinkle-extend` | 2 分音符の語（star、are など）が長さどおりに歌われるか。きらきら星には延ばし（hold）が無いため、`twinkle-*` の 3 ファイルは同じ内容 | | | | |
| タイ | （下の追加の確認） | 小節線をまたぐ音符が 1 音になるか、後半に「la」などが入らないか | | | | |
| 詰め込み・分割 | （下の追加の確認） | 2 モーラを 1 音符に置いた歌詞（例: 「あめ」）と、分割した音符の後半が歌われるか | | | | |
| 3 連符など | （下の追加の確認） | `<type>` の無い音符が、長さどおりに取り込まれるか | | | | |
| 単独の特殊拍 | （下の追加の確認） | 1 つの音符に乗った「ー」「っ」「ん」と、ローマ字の `cl`（っ）が歌われるか | | | | |
| 格子からずれた MIDI | （下の追加の確認） | 書き出し時に格子（32 分音符と 16 分音符の 3 連）へ吸着させる（`snap_quarters`）。1 tick ずれた音符で、細かい休符や短い片が出ないか | OK（実際の曲で、1 tick の音符が消えた） | | | |

### 追加の確認

ふるさとときらきら星には、小節線をまたぐ音符、詰め込み、分割、3 連符、単独の特殊拍、格子からずれた音符が無い。これらは、自分の曲（`fixtures/private/`）を `export_alignment` で書き出して確かめる。見た曲と箇所は、`fixtures/private/notes/` に書く（未発表の歌詞を含むため、この表には書かない）。

## 歌詞付き SMF（`smf-lyrics`）

トラック名は既定では書かない（`track_name` は未指定）。

| 確認項目 | 見るファイル | 見るところ | Synthesizer V Studio 2 | VOICEVOX | CeVIO AI | OpenUtau |
|---|---|---|---|---|---|---|
| 開けるか | `furusato-hiragana-dash` | 取り込みでエラーや警告が出ないか | | | | |
| 歌詞のずれ | `furusato-hiragana-dash` | 1 音符 1 モーラで、歌詞が音符とずれていないか（1 音ずれていないか） | | | | |
| テンポ・拍子 | `furusato-hiragana-dash` | 3/4 拍子、4 分音符 = 80 になるか | | | | |
| 延ばし（dash） | `furusato-hiragana-dash` | 3 フレーズ目の延ばしの音符が、前の音を伸ばして歌われるか（「la」などが入らないか）。歌詞「-」が延ばしとして解釈されるか | | | | |
| 延ばし（long_vowel） | `furusato-hiragana-long_vowel` | 同上。歌詞「ー」が延ばしとして解釈されるか | | | | |
| 延ばし（none） | `furusato-hiragana-none` | 歌詞の無い音符が、前の音を伸ばすか、「la」などで歌われるか | | | | |
| ひらがな | `furusato-hiragana-dash` | 正しく読まれるか | | | | |
| カタカナ | `furusato-katakana-dash` | 正しく読まれるか | | | | |
| ローマ字 | `furusato-romaji-dash` | 正しく読まれるか（`shi`、`tsu` など） | | | | |
| 文字コード（UTF-8） | `furusato-hiragana-dash` | 歌詞が文字化けしないか。CeVIO AI は取り込みの設定で文字コードを UTF-8 にして確かめる | | | | |
| 文字コード（Shift_JIS） | `furusato-hiragana-dash-sjis` | 歌詞が文字化けしないか。CeVIO AI は取り込みの既定が Shift_JIS | | | | |
| トラック名が歌詞に混ざらないか | `furusato-hiragana-dash` | トラック名を書いていないので、先頭の歌詞がずれないか（design.md 6.1） | | | | |
| 英語の音節 | `twinkle-dash` | 音節の断片（`Twin`、`kle`）を歌詞に入れて、語として正しく歌われるか（`syllabic` は載らない） | | | | |

## 気づいたこと

確認中に気づいたこと（ソフトごとの癖、推奨するオプションの組）を書く。
