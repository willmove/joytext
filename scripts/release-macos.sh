#!/bin/bash
# Sign a completed bundle. Keep distribution credentials out of the Cargo build.
set -euo pipefail

if [[ $(uname -s) != Darwin || $# -gt 2 ]]; then
    echo "Usage on macOS: $0 [path/to/JoyText.app [output-directory]]" >&2
    exit 1
fi

source_app=${1:-target/macos/JoyText.app}
output=${2:-target/macos}
codesign --verify --strict -R='identifier "com.willmove.joytext"' "$source_app"
arch=$(lipo -archs "$source_app/Contents/MacOS/joytext")
case "$arch" in
    arm64|x86_64) ;;
    *) echo "Unexpected JoyText architecture: $arch" >&2; exit 1 ;;
esac

work=$(mktemp -d)
keychain=
cleanup() {
    if [[ -n $keychain ]]; then
        security delete-keychain "$keychain" || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT

if [[ -n ${APPLE_NOTARY_PROFILE:-} ]]; then
    auth=(--keychain-profile "$APPLE_NOTARY_PROFILE")
else
    : "${APPLE_API_KEY_BASE64:?Set APPLE_NOTARY_PROFILE or provide an App Store Connect API key}"
    : "${APPLE_API_KEY_ID:?Missing App Store Connect key ID}"
    printf '%s' "$APPLE_API_KEY_BASE64" | base64 -D > "$work/AuthKey.p8"
    unset APPLE_API_KEY_BASE64
    auth=(--key "$work/AuthKey.p8" --key-id "$APPLE_API_KEY_ID")
    if [[ -n ${APPLE_API_ISSUER_ID:-} ]]; then
        auth+=(--issuer "$APPLE_API_ISSUER_ID")
    fi
fi

sign=(--force --options runtime --timestamp)
if [[ -n ${MACOS_CERTIFICATE_BASE64:-} ]]; then
    : "${MACOS_CERTIFICATE_PASSWORD:?Missing Developer ID .p12 password}"
    printf '%s' "$MACOS_CERTIFICATE_BASE64" | base64 -D > "$work/DeveloperID.p12"
    unset MACOS_CERTIFICATE_BASE64
    password=$(openssl rand -hex 32)
    keychain="$work/signing.keychain-db"
    # The trust evaluator also needs to find the intermediate certificate.
    # Keep existing search entries. Deleting the temporary keychain removes it.
    search=("$keychain")
    while IFS= read -r entry; do
        search+=("$entry")
    done < <(security list-keychains -d user | sed -n 's/^[[:space:]]*"\(.*\)"$/\1/p')
    security create-keychain -p "$password" "$keychain"
    security list-keychains -d user -s "${search[@]}"
    security unlock-keychain -p "$password" "$keychain"
    security import "$work/DeveloperID.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" \
        -x -T /usr/bin/codesign
    unset MACOS_CERTIFICATE_PASSWORD
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
    identity=$(security find-identity -v -p codesigning "$keychain" |
        awk '/"Developer ID Application: / { print $2 }')
    if [[ ! $identity =~ ^[[:xdigit:]]{40}$ ]]; then
        echo 'Expected one valid Developer ID Application identity in the .p12.' >&2
        exit 1
    fi
    sign+=(--keychain "$keychain")
else
    identity=${MACOS_SIGNING_IDENTITY:?Set MACOS_SIGNING_IDENTITY or provide a Developer ID .p12}
fi

app="$work/JoyText.app"
ditto "$source_app" "$app"
codesign "${sign[@]}" --sign "$identity" "$app"
if [[ -n $keychain ]]; then
    security delete-keychain "$keychain"
    keychain=
fi
requirement='identifier "com.willmove.joytext" and anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
codesign --verify --strict -R="$requirement" "$app"

# A successful upload alone does not mean Apple accepted the application.
ditto -c -k --keepParent "$app" "$work/submission.zip"
result="$work/result.json"
if ! xcrun notarytool submit "$work/submission.zip" "${auth[@]}" --wait --timeout 30m \
    --output-format json > "$result"; then
    cat "$result" >&2
    exit 1
fi
cat "$result"
if [[ $(plutil -extract status raw -o - "$result") != Accepted ]]; then
    id=$(plutil -extract id raw -o - "$result")
    xcrun notarytool log "$id" "${auth[@]}" >&2 || true
    exit 1
fi

# Staple the app, then test exactly what users get when they unpack the new ZIP.
xcrun stapler staple "$app"
archive="JoyText-macos-$arch.zip"
ditto -c -k --keepParent "$app" "$work/$archive"
ditto -x -k "$work/$archive" "$work/unpacked"
unpacked="$work/unpacked/JoyText.app"
codesign --verify --strict -R="$requirement" "$unpacked"
xcrun stapler validate "$unpacked"
spctl --assess --type execute --verbose=4 "$unpacked"
if command -v syspolicy_check >/dev/null; then
    syspolicy_check distribution "$unpacked"
fi
mkdir -p "$output"
mv "$work/$archive" "$output/$archive"
printf '%s\n' "$output/$archive"
