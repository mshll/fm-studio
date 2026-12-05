#!/usr/bin/env bash
set -euo pipefail

channel=$1
version=$2
out=$3
prev=prev-$channel

vpk download github --repoUrl "$REPO_URL" --token "$GITHUB_TOKEN" --channel "$channel" -o "$prev"

mkdir -p "$out"
shopt -s nullglob
for package in "$prev"/*.nupkg; do
  name=$(basename "$package")
  if [[ $name == "FMStudio-$version-full.nupkg" || $name == "FMStudio-$version-$channel-full.nupkg" ]]; then
    echo "::warning::$name has the version being packed, so this release gets no delta package"
  else
    cp "$package" "$out/"
  fi
done
