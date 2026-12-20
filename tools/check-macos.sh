#!/bin/sh
# Vérification des types de TitanFox pour macOS depuis Linux, sans Mac ni SDK
# Apple : `cargo check` n'édite pas de liens, on remplace donc le compilateur C,
# `xcrun` et la bibliothèque de shaders Metal par des substituts vides.
#
#   rustup target add aarch64-apple-darwin
#   tools/check-macos.sh -p titanfox
#
# Seule la compilation Rust est vérifiée : le code C/Objective-C et les
# shaders ne sont pas compilés, et rien ne tourne. Le vrai build reste celui
# de la CI (lancement manuel avec macos=true).
set -e
cd "$(dirname "$0")/.."
T=target/outils-macos
mkdir -p "$T/bin"

# Se présente comme clang et crée des objets vides.
cat > "$T/fake-cc" <<'CC'
#!/bin/sh
out=""; prev=""
for a in "$@"; do
  [ "$prev" = "-o" ] && out="$a"
  case "$a" in -Fo*) out="${a#-Fo}";; esac
  prev="$a"
done
case " $* " in *" -E "*) echo "clang"; exit 0;; esac
[ -n "$out" ] && : > "$out"
exit 0
CC

# Crée la sortie demandée (shaders Metal), vide.
cat > "$T/bin/xcrun" <<'XC'
#!/bin/sh
out=""; prev=""
for a in "$@"; do [ "$prev" = "-o" ] && out="$a"; prev="$a"; done
[ -n "$out" ] && : > "$out"
exit 0
XC
chmod +x "$T/fake-cc" "$T/bin/xcrun"

check() {
  PATH="$PWD/$T/bin:$PATH" SDKROOT=macosx \
    CC_aarch64_apple_darwin="$PWD/$T/fake-cc" CXX_aarch64_apple_darwin="$PWD/$T/fake-cc" \
    AR_aarch64_apple_darwin=ar \
    cargo check --target aarch64-apple-darwin "$@"
}

# Le script de build de GPUI ne compile ses shaders que sur un Mac : la
# bibliothèque attendue est créée vide, après un premier passage si besoin.
touch_metallib() {
  for d in $(find target/aarch64-apple-darwin/debug/build -path "*gpui_platform_apple*" -type d -name out 2>/dev/null); do
    touch "$d/shaders.metallib"
  done
}
touch_metallib
if ! check "$@"; then
  touch_metallib
  check "$@"
fi
