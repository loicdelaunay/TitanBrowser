#!/usr/bin/env bash
# Assemble TitanFox.app (macOS) : binaires, icône, Info.plist, signature locale.
# Utilisation : macos_app.sh <version> <dossier de sortie> <binaire>...
set -euo pipefail
version="$1"
dist="$2"
shift 2
contents="$dist/TitanFox.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
cp "$@" "$contents/MacOS/"

# Icône (Dock, Finder, Launchpad) : jeu de tailles tiré de l'image 1024 px,
# assemblé en .icns par les outils d'Apple.
icon="$(cd "$(dirname "$0")/../.." && pwd)/shell/assets/macos/TitanFox-1024.png"
iconset="$(mktemp -d)/TitanFox.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$icon" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$icon" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/TitanFox.icns"
cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>TitanFox</string>
  <key>CFBundleDisplayName</key><string>TitanFox</string>
  <key>CFBundleIdentifier</key><string>io.github.loicdelaunay.titanfox</string>
  <key>CFBundleExecutable</key><string>titanfox</string>
  <key>CFBundleIconFile</key><string>TitanFox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <!-- Adresses web et pages : TitanFox figure parmi les navigateurs de macOS. -->
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>Adresse web</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string></array>
    </dict>
  </array>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Page web</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Default</string>
      <key>LSItemContentTypes</key><array><string>public.html</string><string>public.xhtml</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Document</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>com.adobe.pdf</string><string>public.svg-image</string></array>
    </dict>
  </array>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key>
  <dict><key>NSAllowsArbitraryLoadsInWebContent</key><true/></dict>
  <key>NSCameraUsageDescription</key><string>Les sites que vous visitez peuvent demander la caméra (visioconférence).</string>
  <key>NSMicrophoneUsageDescription</key><string>Les sites que vous visitez peuvent demander le micro (visioconférence, dictée).</string>
  <key>NSLocationWhenInUseUsageDescription</key><string>Les sites que vous visitez peuvent demander votre position.</string>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"
# Signature locale (ad hoc) : macOS lance l'application après « Ouvrir quand même ».
codesign --force --deep --sign - "$dist/TitanFox.app"
