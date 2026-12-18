#!/usr/bin/env bash
# Creates, once per Mac, the self-signed code signing certificate scripts/bundle.sh signs with
# (design D12). macOS then keys Full Disk Access and the Keychain grant to this certificate
# instead of to one build, so a rebuild keeps them.
#
# Whoever can sign with this key can mint code those grants trust, so the key lives in its own
# keychain with its own password, locked again a minute after use: no program can sign silently.
# Run it in a terminal; it asks for that password.
#
# --replace retires the current key for a new one: builds signed with the old key, released ones
# included, no longer meet the requirement of the new builds, so they cannot borrow grants given
# to them. The old keychain is moved aside, not deleted. Everyone grants Full Disk Access and the
# Keychain item again, and copies of the old builds cannot update themselves to the new ones.
set -euo pipefail

name="ytmusic-tray local signing"
keychain="$HOME/Library/Keychains/ytmusic-tray-signing.keychain-db"
login="$HOME/Library/Keychains/login.keychain-db"

# Exact-name identities in a keychain, one SHA-1 per line.
identities_in() {
    security find-identity -p codesigning "$1" 2>/dev/null \
        | awk '$3 == "\"ytmusic-tray" && $4 == "local" && $5 == "signing\"" {print $2}' | sort -u
}

# An earlier version of this script kept the key in the login keychain, where any program could
# sign with it unasked. Remove it; grants made to its builds go with it.
for old in $(identities_in "$login"); do
    security delete-identity -Z "$old" "$login" >/dev/null
    echo "Removed the old signing identity from the login keychain."
done

if [[ -e "$keychain" && "${1:-}" == "--replace" ]]; then
    retired="${keychain%.keychain-db}-retired-$(date +%Y%m%d-%H%M%S).keychain-db"
    # Off the search list first, if it is there, so nothing finds the old key by name any more.
    remaining=()
    listed=no
    while IFS= read -r entry; do
        entry="${entry#"${entry%%[![:space:]]*}"}"
        entry="${entry%\"}"; entry="${entry#\"}"
        if [[ "$entry" == "$keychain" ]]; then listed=yes; else remaining+=("$entry"); fi
    done < <(security list-keychains -d user)
    if [[ "$listed" == yes && "${#remaining[@]}" -gt 0 ]]; then
        security list-keychains -d user -s "${remaining[@]}"
    elif [[ "$listed" == yes ]]; then
        security list-keychains -d user -s "$login"
    fi
    mv "$keychain" "$retired"
    echo "The old signing keychain is now $retired."
    echo "Once the new build is installed and works, delete it: security delete-keychain \"$retired\""
fi
if [[ -e "$keychain" ]]; then
    echo "The signing keychain already exists: $keychain (--replace makes a new key)"
    exit 0
fi

echo "Choose a password for the signing keychain. macOS asks for it at every build."
security create-keychain "$keychain"
security set-keychain-settings -l -u -t 60 "$keychain"

work="$(mktemp -d)"
trap 'rm -rf "$work"; security lock-keychain "$keychain" 2>/dev/null || true' EXIT
chmod 700 "$work"

cat > "$work/cert.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $name
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF

# The system LibreSSL writes a PKCS#12 file that `security import` can read.
pass="$(/usr/bin/openssl rand -hex 16)"
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$work/cert.cnf" \
    -keyout "$work/key.pem" -out "$work/cert.pem" 2>/dev/null
/usr/bin/openssl pkcs12 -export -inkey "$work/key.pem" -in "$work/cert.pem" -name "$name" \
    -passout "pass:$pass" -out "$work/cert.p12"
security import "$work/cert.p12" -k "$keychain" -P "$pass" -x -T /usr/bin/codesign >/dev/null

echo "Created \"$name\" in $keychain."
