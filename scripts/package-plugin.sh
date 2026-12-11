#!/bin/sh
# 配布用のプラグインの zip を作る。
#
# 使い方: scripts/package-plugin.sh <版> <バイナリのディレクトリ> <第三者ライセンスのファイル> <出力先>
#
# バイナリのディレクトリには <OS>-<CPU>/lyricfit-mcp（Windows は lyricfit-mcp.exe）を置く。
# 作る zip:
#   lyricfit-<版>.zip          macOS と Linux 用。server/run.sh が OS と CPU で選ぶ
#   lyricfit-windows-<版>.zip  Windows 用。.mcp.json が .exe を直接起動する
# 環境変数 PLATFORMS で入れる OS と CPU を絞れる（手元での確認用）。リリースでは全部を入れる。
set -eu

if [ $# -ne 4 ]; then
	echo "使い方: $0 <版> <バイナリのディレクトリ> <第三者ライセンスのファイル> <出力先>" >&2
	exit 2
fi

version=$1
bin_dir=$(cd "$2" && pwd)
third_party=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
mkdir -p "$4"
out_dir=$(cd "$4" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)
platforms=${PLATFORMS:-darwin-arm64 darwin-x86_64 linux-x86_64 windows-x86_64}

manifest_version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$root/plugin/.claude-plugin/plugin.json")
if [ "$manifest_version" != "$version" ]; then
	echo "plugin.json の version（$manifest_version）が $version と違います" >&2
	exit 1
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# 開発中に plugin/server/ の下へ置いたバイナリを混ぜないため、入れるファイルを列挙する。
copy_common() {
	dest=$1
	mkdir -p "$dest/server" "$dest/licenses"
	cp -R "$root/plugin/.claude-plugin" "$root/plugin/skills" "$dest/"
	cp "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$dest/"
	cp "$root/lyricfit-jdic/NOTICE.txt" "$dest/licenses/naist-jdic-NOTICE.txt"
	cp "$root/lyricfit-core/dict/cmudict/LICENSE" "$dest/licenses/cmudict-LICENSE"
	cp "$third_party" "$dest/licenses/THIRD_PARTY_LICENSES.html"
}

validate() {
	if command -v claude >/dev/null 2>&1; then
		claude plugin validate "$1" --strict >/dev/null
	fi
}

make_zip() {
	src=$1
	zip_path=$2
	rm -f "$zip_path"
	(cd "$src" && zip -q -r -9 -X "$zip_path" .)
}

unix=$stage/unix
copy_common "$unix"
cp "$root/plugin/.mcp.json" "$unix/"
install -m 755 "$root/plugin/server/run.sh" "$unix/server/run.sh"
unix_count=0
for p in $platforms; do
	case $p in
	windows-*) continue ;;
	esac
	mkdir -p "$unix/server/$p"
	install -m 755 "$bin_dir/$p/lyricfit-mcp" "$unix/server/$p/lyricfit-mcp"
	unix_count=$((unix_count + 1))
done
if [ "$unix_count" -gt 0 ]; then
	validate "$unix"
	make_zip "$unix" "$out_dir/lyricfit-$version.zip"
	# 実行ビットが zip に記録されたかを確かめる。展開側で残るかは run.sh が面倒を見る。
	if zipinfo "$out_dir/lyricfit-$version.zip" 'server/*' | grep -v '^-rwx' | grep -q '^-'; then
		echo "zip の中に実行ビットの無いファイルがあります" >&2
		zipinfo "$out_dir/lyricfit-$version.zip" 'server/*' >&2
		exit 1
	fi
fi

case " $platforms " in
*" windows-x86_64 "*)
	win=$stage/windows
	copy_common "$win"
	cp "$root/packaging/windows/.mcp.json" "$win/"
	cp "$bin_dir/windows-x86_64/lyricfit-mcp.exe" "$win/server/lyricfit-mcp.exe"
	validate "$win"
	make_zip "$win" "$out_dir/lyricfit-windows-$version.zip"
	;;
esac

(cd "$out_dir" && sha256sum lyricfit-*"$version".zip)
