#!/bin/sh
# .claude-plugin/marketplace.json を、指定した版のリリースの zip を指すように書き出す。
#
# 使い方: scripts/write-marketplace.sh <版> <lyricfit の zip の sha256> <lyricfit-windows の zip の sha256>
#
# 版はプラグインの plugin.json にだけ書く。marketplace のエントリにも書くと、食い違ったときに plugin.json が勝ち、
# 警告が出るため。
set -eu

if [ $# -ne 3 ]; then
	echo "使い方: $0 <版> <lyricfit の sha256> <lyricfit-windows の sha256>" >&2
	exit 2
fi

version=$1
sha_unix=$2
sha_win=$3
repo=${GITHUB_REPOSITORY:-asatake/lyricfit}
root=$(cd "$(dirname "$0")/.." && pwd)
base="https://github.com/$repo/releases/download/v$version"

for sha in "$sha_unix" "$sha_win"; do
	if ! printf '%s' "$sha" | grep -Eq '^[0-9a-f]{64}$'; then
		echo "sha256 は 16 進 64 文字で指定してください: $sha" >&2
		exit 2
	fi
done

mkdir -p "$root/.claude-plugin"
cat >"$root/.claude-plugin/marketplace.json" <<EOF
{
  "name": "lyricfit",
  "description": "曲先（メロディ先行）の作詞を支援する lyricfit のプラグイン。",
  "owner": {
    "name": "asatake"
  },
  "plugins": [
    {
      "name": "lyricfit",
      "description": "曲先（メロディ先行）の作詞を支援する。MIDI のボーカルメロディに歌詞が乗るかを、ローカルの MCP サーバーで決定論的に検証する。macOS（Apple シリコン、Intel）と Linux（x86_64）用。",
      "source": {
        "source": "archive",
        "url": "$base/lyricfit-$version.zip",
        "sha256": "$sha_unix"
      }
    },
    {
      "name": "lyricfit-windows",
      "description": "lyricfit の Windows（x86_64）用。中身は lyricfit と同じ。",
      "source": {
        "source": "archive",
        "url": "$base/lyricfit-windows-$version.zip",
        "sha256": "$sha_win"
      }
    }
  ]
}
EOF
