#!/usr/bin/env bash
set -euo pipefail

releases=$1
version=$2
dest=$3
signer=${4:-adhoc}

verify_bundle() {
  local app=$1
  codesign -dv --verbose=2 "$app" 2>&1 | tee codesign.txt
  if [ "$signer" = adhoc ]; then
    grep -q '^Signature=adhoc$' codesign.txt
  else
    grep -qF "Authority=$signer (" codesign.txt
  fi
  codesign --verify --deep --strict --verbose=2 "$app"
  test "$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")" = "$version"
  test "$(plutil -extract CFBundleVersion raw "$app/Contents/Info.plist")" = "$version"
  test "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" = com.mshll.fmstudio
  test -f "$app/Contents/Resources/$(plutil -extract CFBundleIconFile raw "$app/Contents/Info.plist")"
}

rm -rf "$dest"
ditto -x -k "$releases/FMStudio-osx-Portable.zip" "$dest/portable"
app=$(find "$dest/portable" -maxdepth 1 -name '*.app' -print -quit)
verify_bundle "$app"

pkgutil --expand-full "$releases/FMStudio-osx-Setup.pkg" "$dest/pkg"
pkg_app=$(find "$dest/pkg" -name '*.app' -type d -prune -print -quit)
verify_bundle "$pkg_app"

if [ "$signer" != adhoc ]; then
  xcrun stapler validate "$app"
  xcrun stapler validate "$pkg_app"
  pkgutil --check-signature "$releases/FMStudio-osx-Setup.pkg"
  spctl -a -t install -vv "$releases/FMStudio-osx-Setup.pkg"
fi

echo "app=$app" >> "$GITHUB_OUTPUT"
