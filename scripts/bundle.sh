#!/usr/bin/env bash
# Builds target/Дзиґа.app: a menu-bar-only app (LSUIElement), signed locally (design D12).
# Usage: scripts/bundle.sh [--install | --pkg]
#   --install  also copies it to ~/Applications
#   --pkg      also builds the installer target/dzyga-<version>-arm64.pkg, to hand to others, and
#              the update archive target/dzyga-<version>-arm64.zip; a release carries both
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="Дзиґа"
app="target/$name.app"

# Keep the builder's home folder out of the binary (panic locations carry source paths) and drop
# symbols; both only change this build, not `cargo build --release` run by hand.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ --remap-path-prefix=$HOME/.cargo/registry/src=/cargo --remap-path-prefix=$root=/ytmusic-tray"
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --release
if strings target/release/ytmusic-tray | grep -q "$HOME"; then
    echo "The binary still contains $HOME; not bundling." >&2
    exit 1
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/ytmusic-tray "$app/Contents/MacOS/ytmusic-tray"

# The icon is drawn by scripts/make-icon.py.
iconset="$(mktemp -d)/AppIcon.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"
rm -rf "$(dirname "$iconset")"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>local.ytmusic-tray</string>
    <key>CFBundleName</key>
    <string>${name}</string>
    <key>CFBundleDisplayName</key>
    <string>${name}</string>
    <key>CFBundleDevelopmentRegion</key>
    <string>uk</string>
    <key>CFBundleLocalizations</key>
    <array>
        <string>uk</string>
        <string>en</string>
    </array>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleExecutable</key>
    <string>ytmusic-tray</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundleVersion</key>
    <string>${version}</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

plutil -lint "$app/Contents/Info.plist" >/dev/null
# Signed with the hardened runtime, so no library can be injected into a process that holds Full
# Disk Access. With the certificate from scripts/make-signing-cert.sh macOS keeps its grants across
# rebuilds; without it the signature is ad-hoc and every build has to be granted again. The key is
# looked up only in its own keychain and by its exact name; macOS asks for that keychain's password
# to sign, and the keychain is locked again right after.
keychain="$HOME/Library/Keychains/ytmusic-tray-signing.keychain-db"
identities=""
if [[ -e "$keychain" ]]; then
    identities="$(security find-identity -p codesigning "$keychain" 2>/dev/null \
        | awk '$3 == "\"ytmusic-tray" && $4 == "local" && $5 == "signing\"" {print $2}' | sort -u)"
fi
if [[ "$(wc -l <<<"$identities")" -gt 1 ]]; then
    echo "More than one \"ytmusic-tray local signing\" identity in $keychain; not signing." >&2
    exit 1
fi
if [[ -z "$identities" && "${1:-}" == "--pkg" ]]; then
    # An ad-hoc release could never update itself, and every install of it would lose its grants.
    echo "No signing certificate; a release must be signed. Run scripts/make-signing-cert.sh once." >&2
    exit 1
fi
if [[ -n "$identities" ]]; then
    codesign --force --options runtime --keychain "$keychain" --sign "$identities" "$app"
    security lock-keychain "$keychain"
else
    echo "No signing certificate; signing ad-hoc. Run scripts/make-signing-cert.sh once to keep grants across rebuilds." >&2
    codesign --force --options runtime --sign - "$app"
fi

if [[ "${1:-}" == "--pkg" ]]; then
    # An installer rather than a zip: the installer puts the app straight into /Applications without
    # the quarantine flag, so macOS never runs it from an App Translocation mount, and only the
    # installer itself has to be let through Privacy & Security once.
    pkg="target/dzyga-${version}-arm64.pkg"
    stage="$(mktemp -d)"
    trap 'rm -rf "$stage"' EXIT
    mkdir -p "$stage/root" "$stage/scripts" "$stage/resources" "$stage/packages"
    cp -R "$app" "$stage/root/"
    # Not relocatable: otherwise Installer updates whatever copy with this identifier it finds,
    # wherever it lies (Downloads, a translocated path), instead of the one in /Applications.
    pkgbuild --analyze --root "$stage/root" "$stage/components.plist" >/dev/null
    plutil -replace 0.BundleIsRelocatable -bool NO "$stage/components.plist"
    cat > "$stage/scripts/preinstall" <<'SH'
#!/bin/sh
# The logged-in person's running copy is quit, so the new one is what runs afterwards. Other
# people's copies keep running the old build until they restart it.
user="$(/usr/bin/stat -f %Su /dev/console)"
if [ -n "$user" ] && [ "$user" != "root" ]; then
    /usr/bin/pkill -u "$user" -x ytmusic-tray
fi
exit 0
SH
    cat > "$stage/scripts/postinstall" <<SH
#!/bin/sh
# Gives the person sitting at the Mac, if they are an administrator, their own copy of the app, so
# later updates from inside the app replace it without a password; then starts it for them, not
# as root. Root never changes an owner here: /Applications is writable by every administrator, and
# a chown of whatever lies there could be pointed at system files through hard links. The copy is
# made by the person's own processes instead, so it can hold nothing they could not read anyway.
user="\$(/usr/bin/stat -f %Su /dev/console)"
app="\$2/${name}.app"
[ -n "\$user" ] && [ "\$user" != "root" ] || exit 0
as_user() { /usr/bin/sudo -u "\$user" "\$@"; }
if /usr/sbin/dseditgroup -o checkmember -m "\$user" admin >/dev/null 2>&1; then
    copy="\$(as_user /usr/bin/mktemp -d "\$2/.${name}.app.XXXXXX")" || copy=""
    if [ -n "\$copy" ] && as_user /usr/bin/ditto "\$app" "\$copy" && as_user /bin/chmod 755 "\$copy"; then
        /bin/rm -rf "\$app" && as_user /bin/mv "\$copy" "\$app"
    fi
    # A leftover copy is the person's and theirs to delete; kept if it is the only one left.
    if [ -n "\$copy" ] && [ -d "\$app" ]; then
        as_user /bin/rm -rf "\$copy"
    fi
fi
/bin/launchctl asuser "\$(/usr/bin/id -u "\$user")" /usr/bin/sudo -u "\$user" /usr/bin/open "\$app"
exit 0
SH
    chmod 755 "$stage/scripts/preinstall" "$stage/scripts/postinstall"
    pkgbuild --root "$stage/root" --component-plist "$stage/components.plist" \
        --identifier local.ytmusic-tray --version "$version" --install-location /Applications \
        --scripts "$stage/scripts" "$stage/packages/ytmusic-tray.pkg" >/dev/null
    # Installer reads a plain text page in the system encoding, so the pages go in as UTF-8 HTML:
    # the install note before installing, what comes next after it.
    as_html() {
        printf '<!DOCTYPE html><html><head><meta charset="utf-8"></head>'
        printf '<body style="font: 13px -apple-system; white-space: pre-wrap">'
        sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' "$1"
        printf '</body></html>\n'
    }
    as_html scripts/install-note.txt > "$stage/resources/readme.html"
    as_html scripts/install-done.txt > "$stage/resources/conclusion.html"
    cat > "$stage/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>${name}</title>
    <readme file="readme.html" mime-type="text/html"/>
    <conclusion file="conclusion.html" mime-type="text/html"/>
    <options customize="never" require-scripts="false" hostArchitectures="arm64"/>
    <domains enable_anywhere="false" enable_currentUserHome="false" enable_localSystem="true"/>
    <volume-check>
        <allowed-os-versions>
            <os-version min="13.0"/>
        </allowed-os-versions>
    </volume-check>
    <choices-outline>
        <line choice="local.ytmusic-tray"/>
    </choices-outline>
    <choice id="local.ytmusic-tray" visible="false">
        <pkg-ref id="local.ytmusic-tray"/>
    </choice>
    <pkg-ref id="local.ytmusic-tray" version="${version}" onConclusion="none">ytmusic-tray.pkg</pkg-ref>
</installer-gui-script>
XML
    rm -f "$pkg"
    productbuild --distribution "$stage/distribution.xml" --resources "$stage/resources" \
        --package-path "$stage/packages" "$pkg" >/dev/null
    echo "Packed: $root/$pkg"
    # The app alone, for updates from inside the app, which install it only if the same
    # certificate signed it.
    zip="target/dzyga-${version}-arm64.zip"
    rm -f "$zip"
    ditto -c -k --keepParent --norsrc --noextattr "$app" "$zip"
    echo "Packed: $root/$zip"
    # The package has no Developer ID signature: send this checksum by another channel, so the
    # recipient can check the file with `shasum -a 256` before opening it.
    shasum -a 256 "$pkg" "$zip"
elif [[ "${1:-}" == "--install" ]]; then
    mkdir -p "$HOME/Applications"
    rm -rf "$HOME/Applications/$name.app"
    cp -R "$app" "$HOME/Applications/"
    echo "Installed: $HOME/Applications/$name.app"
else
    echo "Built: $root/$app"
fi
