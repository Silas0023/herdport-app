#!/usr/bin/env bash
# Run on a Mac after stage.py. The only install test runs on a fresh hosted VM.
set -euo pipefail
app=Applications/HerdPort.app
bin=.local/share/herdport/bin
contents="stage/$app/Contents"
mkdir -p "$contents/MacOS" "stage/$bin" package-work
cp assets/icons/herdport.icns "$contents/Resources/HerdPort.icns"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>HerdPort</string>
  <key>CFBundleIdentifier</key><string>local.herdport.app</string>
  <key>CFBundleName</key><string>HerdPort</string>
  <key>CFBundleDisplayName</key><string>HerdPort</string>
  <key>CFBundleIconFile</key><string>HerdPort</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$APP_VERSION</string>
  <key>CFBundleVersion</key><string>$GITHUB_RUN_NUMBER</string>
  <key>NSMicrophoneUsageDescription</key><string>Programs in HerdPort terminals may request voice input.</string>
  <key>NSCameraUsageDescription</key><string>Programs in HerdPort terminals may request camera access.</string>
  <key>NSAppleEventsUsageDescription</key><string>Programs in HerdPort terminals may request AppleScript control.</string>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
universal() {
    lipo -create "inputs/native-macos-aarch64/$1" "inputs/native-macos-x86_64/$1" -output "$2"
    chmod 755 "$2"
    lipo "$2" -verify_arch arm64 x86_64
}
universal herdr-app "$contents/MacOS/HerdPort"
universal herdr-core "stage/$bin/herdr-core"
ln -s herdr-core "stage/$bin/hc"
codesign --force --sign - --identifier local.herdport.core "stage/$bin/herdr-core"
codesign --force --sign - "stage/$app"
codesign --verify --deep --strict "stage/$app"
codesign --verify --strict "stage/$bin/herdr-core"

# Fix the destination even if the user has other copies of the app.
cat > package-work/components.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict>
  <key>RootRelativeBundlePath</key><string>$app</string>
  <key>BundleIsRelocatable</key><false/>
  <key>BundleIsVersionChecked</key><false/>
  <key>BundleHasStrictIdentifier</key><true/>
  <key>BundleOverwriteAction</key><string>upgrade</string>
</dict></array></plist>
PLIST
version="$APP_VERSION.$GITHUB_RUN_NUMBER"
pkgbuild --root stage --component-plist package-work/components.plist \
    --identifier local.herdport.installer --version "$version" --install-location / \
    package-work/HerdPort.pkg
mkdir -p package-work/Resources
# productbuild only includes referenced resources. Use the app's padded
# 128 px icon in the lower-left corner of Installer on every page.
python - "$contents/Resources/HerdPort.icns" <<'PY'
from pathlib import Path
import struct
import sys

with Path(sys.argv[1]).open("rb") as icons:
    icons.seek(8)
    while header := icons.read(8):
        kind, size = struct.unpack(">4sI", header)
        data = icons.read(size - 8)
        if kind == b"ic07" and data.startswith(b"\x89PNG\r\n\x1a\n"):
            Path("package-work/Resources/HerdPort.png").write_bytes(data)
            break
    else:
        raise SystemExit("Missing 128 px HerdPort icon")
PY
cat > package-work/Resources/Welcome.html <<HTML
<!doctype html><html lang="en"><meta charset="utf-8">
<style>body { font: 14px -apple-system, sans-serif; line-height: 1.4; }</style>
<h2>HerdPort $APP_VERSION</h2>
<p>This installer places HerdPort in your Applications folder and installs its
own terminal core under <code>~/.local/share/herdport/bin</code>.</p>
<p>Quit HerdPort before upgrading. This independent fork does not replace Herdr.</p>
</html>
HTML
cat > package-work/Distribution.xml <<XML
<?xml version="1.0" encoding="UTF-8"?>
<installer-gui-script minSpecVersion="2">
  <title>HerdPort $APP_VERSION</title>
  <background file="HerdPort.png" mime-type="image/png" alignment="bottomleft" scaling="none"/>
  <welcome file="Welcome.html" mime-type="text/html"/>
  <domains enable_anywhere="false" enable_currentUserHome="true" enable_localSystem="false"/>
  <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
  <choices-outline><line choice="main"/></choices-outline>
  <choice id="main" visible="false"><pkg-ref id="local.herdport.installer"/></choice>
  <pkg-ref id="local.herdport.installer" version="$version">HerdPort.pkg</pkg-ref>
</installer-gui-script>
XML
pkg="dist/$PACKAGE_NAME-macOS-universal.pkg"
productbuild --distribution package-work/Distribution.xml --package-path package-work --resources package-work/Resources "$pkg"

# Verify the built product, including files outside the installation payload.
pkgutil --expand "$pkg" package-work/expanded
for resource in HerdPort.png Welcome.html; do
    cmp "package-work/Resources/$resource" "package-work/expanded/Resources/$resource"
done
echo "Verified packaged HerdPort artwork and welcome page"

if [[ ${1:-} != --test-install ]]; then exit 0; fi
[[ $RUNNER_ENVIRONMENT == github-hosted ]]
[[ ! -e "$HOME/$app" && ! -e "$HOME/$bin" ]]
/usr/sbin/installer -pkg "$pkg" -target CurrentUserHomeDirectory
export HERDPORT_HOME="$RUNNER_TEMP/herdport-smoke"
codesign --verify --strict --deep "$HOME/$app"
codesign --verify --strict "$HOME/$bin/herdr-core"
test "$(readlink "$HOME/$bin/hc")" = herdr-core
diff -r "stage/$app" "$HOME/$app"
cmp "stage/$bin/herdr-core" "$HOME/$bin/herdr-core"
for arch in arm64 x86_64; do
    desktop=$(arch "-$arch" "$HOME/$app/Contents/MacOS/HerdPort" --version)
    core=$(arch "-$arch" "$HOME/$bin/hc" --version)
    echo "$arch $desktop / $core"
    test "$desktop" = "herdport $APP_VERSION"
    test "$core" = "hc $CORE_VERSION-herdport"
done
cache="$HOME/$app/Contents/Resources/releases/install-releases.py"
python -B "$cache" --check
test_home=$(mktemp -d)
HOME="$test_home" python -B "$cache" --install
HOME="$test_home" python -B "$cache" --install
echo "Verified user-only install, universal app and private core"
