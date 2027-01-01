#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
cargo build --release -p russet-app
stage_root=$(mktemp -d /private/tmp/russet-package.XXXXXX)
trap 'rm -rf "$stage_root"' EXIT
app="$stage_root/Russet.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$PWD/build"
cp target/release/russet-app "$app/Contents/MacOS/russet-app"
chmod +x "$app/Contents/MacOS/russet-app"
cp crates/russet-app/assets/Russet.icns "$app/Contents/Resources/Russet.icns"
cp crates/russet-app/assets/Info.plist "$app/Contents/Info.plist"
find "$app" -exec /usr/bin/xattr -c {} + 2>/dev/null || true

SIGN_ID="${SIGN_IDENTITY:-}"
if [[ -z "$SIGN_ID" ]]; then
  SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/Developer ID Application:/ {print $2; exit}' || true)
fi
if [[ -n "$SIGN_ID" ]]; then
  echo "Signing Russet.app with Developer ID: $SIGN_ID"
  codesign --force --deep --options runtime --entitlements crates/russet-app/assets/Russet-Direct.entitlements --timestamp --sign "$SIGN_ID" "$app"
else
  echo "Signing Russet.app ad-hoc (no Developer ID identity configured)"
  codesign --force --deep --entitlements crates/russet-app/assets/Russet-Direct.entitlements --sign - "$app"
fi
codesign --verify --deep --strict "$app"
ditto -c -k --noextattr --norsrc --keepParent "$app" "$PWD/build/Russet.zip"
if [[ -n "$SIGN_ID" && -n "${NOTARY_PROFILE:-}" ]]; then
  echo "Notarizing Russet.zip via notarytool profile $NOTARY_PROFILE..."
  xcrun notarytool submit "$PWD/build/Russet.zip" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$app"
  ditto -c -k --noextattr --norsrc --keepParent "$app" "$PWD/build/Russet.zip"
fi
rm -rf "$PWD/build/Russet.app"
ditto --noextattr --norsrc "$app" "$PWD/build/Russet.app"
echo "$PWD/build/Russet.app"
