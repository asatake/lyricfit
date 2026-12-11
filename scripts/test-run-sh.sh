#!/bin/sh
# plugin/server/run.sh が、OS と CPU ごとに正しい実行ファイルを選ぶことを確かめる。
#
# 使い方: scripts/test-run-sh.sh
#
# uname を PATH の先頭の偽物に差し替え、実行ファイルは自分の名前と引数を表示するだけのスクリプトにする。
# 引数は 1 つずつ [] で囲んで表示し、空白を含む引数が分かれずに渡ったかを区別する。
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/fakebin" "$work/plugin/server"
cp "$root/plugin/server/run.sh" "$work/plugin/server/run.sh"

cat >"$work/fakebin/uname" <<'EOF'
#!/bin/sh
case $1 in
-s) echo "$FAKE_UNAME_S" ;;
-m) echo "$FAKE_UNAME_M" ;;
*) exit 2 ;;
esac
EOF
chmod +x "$work/fakebin/uname"

for p in darwin-arm64 darwin-x86_64 linux-x86_64; do
	mkdir -p "$work/plugin/server/$p"
	cat >"$work/plugin/server/$p/lyricfit-mcp" <<EOF
#!/bin/sh
printf '%s ' '$p'
for a in "\$@"; do printf '[%s]' "\$a"; done
echo
EOF
	chmod +x "$work/plugin/server/$p/lyricfit-mcp"
done

failures=0

# run_case <uname -s> <uname -m> <期待する終了コード> <期待する標準出力> <標準エラーに含まれるべき文字列（空なら標準エラーも空）>
run_case() {
	set +e
	out=$(FAKE_UNAME_S=$1 FAKE_UNAME_M=$2 PATH="$work/fakebin:$PATH" \
		sh "$work/plugin/server/run.sh" --flag "two words" 2>"$work/stderr")
	code=$?
	set -e
	err=$(cat "$work/stderr")
	if [ -z "$5" ]; then
		err_ok=$([ -z "$err" ] && echo yes || echo no)
	else
		err_ok=$(printf '%s' "$err" | grep -qF -- "$5" && echo yes || echo no)
	fi
	if [ "$code" -ne "$3" ] || [ "$out" != "$4" ] || [ "$err_ok" != yes ]; then
		echo "失敗: $1 $2: 終了コード $code（期待 $3）、出力「$out」（期待「$4」）、エラー「$err」（期待「$5」を含む）" >&2
		failures=$((failures + 1))
	fi
}

run_case Darwin arm64 0 "darwin-arm64 [--flag][two words]" ""
run_case Darwin x86_64 0 "darwin-x86_64 [--flag][two words]" ""
run_case Linux x86_64 0 "linux-x86_64 [--flag][two words]" ""
run_case Linux amd64 0 "linux-x86_64 [--flag][two words]" ""
run_case Linux aarch64 1 "" "linux-arm64 向けの実行ファイルがありません"
run_case FreeBSD x86_64 1 "" "この OS には対応していません: FreeBSD"
run_case Linux riscv64 1 "" "この CPU には対応していません: riscv64"

# zip の展開で実行ビットが落ちた場合
chmod -x "$work/plugin/server/linux-x86_64/lyricfit-mcp"
run_case Linux x86_64 0 "linux-x86_64 [--flag][two words]" ""
if [ ! -x "$work/plugin/server/linux-x86_64/lyricfit-mcp" ]; then
	echo "失敗: 実行ビットが付け直されていない" >&2
	failures=$((failures + 1))
fi

if [ "$failures" -ne 0 ]; then
	echo "run.sh のテスト: $failures 件失敗" >&2
	exit 1
fi
echo "run.sh のテスト: すべて成功"
