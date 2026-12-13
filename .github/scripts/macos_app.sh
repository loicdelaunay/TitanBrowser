#!/usr/bin/env bash
# Assemble TitanFox.app (macOS) : binaires, Info.plist, signature locale.
# Utilisation : macos_app.sh <version> <dossier de sortie> <binaire>...
set -euo pipefail
version="$1"
dist="$2"
shift 2
contents="$dist/TitanFox.app/Contents"
mkdir -p "$contents/MacOS"
cp "$@" "$contents/MacOS/"
cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>TitanFox</string>
  <key>CFBundleDisplayName</key><string>TitanFox</string>
  <key>CFBundleIdentifier</key><string>io.github.loicdelaunay.titanfox</string>
  <key>CFBundleExecutable</key><string>titanfox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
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
# Signature locale (ad hoc) : macOS lance l'application après « Ouvrir quand même ».
codesign --force --deep --sign - "$dist/TitanFox.app"
