#!/bin/sh
# プラグインの MCP 設定では OS と CPU ごとに起動するファイルを分けられないため、ここで選ぶ。
set -eu

dir=$(dirname "$0")

case "$(uname -s)" in
Darwin) os=darwin ;;
Linux) os=linux ;;
*)
	echo "lyricfit: この OS には対応していません: $(uname -s)" >&2
	exit 1
	;;
esac

case "$(uname -m)" in
arm64 | aarch64) arch=arm64 ;;
x86_64 | amd64) arch=x86_64 ;;
*)
	echo "lyricfit: この CPU には対応していません: $(uname -m)" >&2
	exit 1
	;;
esac

bin="$dir/$os-$arch/lyricfit-mcp"
if [ ! -f "$bin" ]; then
	echo "lyricfit: $os-$arch 向けの実行ファイルがありません: $bin" >&2
	exit 1
fi

# zip の展開で実行ビットが残るかは Claude Code の文書に無いため、落ちていれば付け直す。
if [ ! -x "$bin" ]; then
	chmod +x "$bin"
fi

exec "$bin" "$@"
