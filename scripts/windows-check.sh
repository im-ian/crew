#!/usr/bin/env bash
# 맥에서 윈도우용 Rust 컴파일(타입 검사)을 해 본다. 링크는 하지 않는다.
#   ./scripts/windows-check.sh [x86_64-pc-windows-msvc | aarch64-pc-windows-msvc]
# 처음 한 번: rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc
#
# ring(TLS)과 tauri-build(윈도우 리소스)가 C·리소스 컴파일러를 부르는데, 맥에는
# 윈도우 헤더가 없다. 그래서 그 도구들만 빈 결과를 내는 흉내(stub)로 바꾼다.
# 이 검사는 Rust 코드가 윈도우에서 컴파일되는지만 본다. 실행·링크는 CI의 윈도우 잡이 한다.
set -eu

target=${1:-x86_64-pc-windows-msvc}
root=$(git rev-parse --show-toplevel)
stubs=$(mktemp -d)
trap 'rm -rf "$stubs"' EXIT

# C 컴파일러(이름이 cc 면 맥의 링커까지 가로채므로 stub-cc 로 둔다): -o 또는 -Fo 로 받은 출력 파일을 빈 파일로 만든다.
cat >"$stubs/stub-cc" <<'SH'
#!/bin/sh
prev=""
for a in "$@"; do
  case "$a" in -Fo*) : >"${a#-Fo}" ;; esac
  [ "$prev" = "-o" ] && : >"$a"
  prev="$a"
done
exit 0
SH
# 보관 도구: -out:파일 로 받은 출력 파일을 빈 파일로 만든다.
cat >"$stubs/ar" <<'SH'
#!/bin/sh
for a in "$@"; do
  case "$a" in -out:* | -OUT:* | /OUT:* | /out:*) : >"${a#*:}" ;; esac
done
exit 0
SH
# 리소스 컴파일러: /FO 로 받은 출력 파일을 빈 파일로 만든다.
cat >"$stubs/llvm-rc" <<'SH'
#!/bin/sh
prev=""
for a in "$@"; do
  case "$a" in /FO* | -FO* | /fo* | -fo*) f="${a#??}"; f="${f#O}"; [ -n "$f" ] && : >"$f" ;; esac
  case "$prev" in /FO | -FO | /fo | -fo) : >"$a" ;; esac
  prev="$a"
done
exit 0
SH
chmod +x "$stubs/stub-cc" "$stubs/ar" "$stubs/llvm-rc"
# ARM64용 ring 은 컴파일러 이름을 clang 으로 직접 부른다.
cp "$stubs/stub-cc" "$stubs/clang"
cp "$stubs/ar" "$stubs/llvm-lib"
cp "$stubs/ar" "$stubs/llvm-ar"

key=${target//-/_}
cd "$root"
# sccache 같은 rustc 래퍼는 흉내 컴파일러를 못 알아본다.
export RUSTC_WRAPPER=
export PATH="$stubs:$PATH"
export "CC_$key=$stubs/stub-cc" "AR_$key=$stubs/ar"
exec cargo check -p crew --target "$target" "${@:2}"
