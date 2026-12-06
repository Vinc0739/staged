#!/usr/bin/env bash
# Reproduziert den Import der Phosphor-Icons (Gewicht "regular") aus dem
# offiziellen npm-Paket @phosphor-icons/core in assets/icons/phosphor/.
# Voraussetzungen: bash, npm, node, tar. Aufruf: tools/fetch-phosphor.sh
set -euo pipefail

VERSION="2.1.1"
INTEGRITY="sha512-v4ARvrip4qBCImOE5rmPUylOEK4iiED9ZyKjcvzuezqMaiRASCHKcRIuvvxL/twvLpkfnEODCOJp5dM4eZilxQ=="

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="$root/assets/icons/phosphor"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cd "$work"
npm pack "@phosphor-icons/core@$VERSION" --silent >/dev/null
actual="$(npm view "@phosphor-icons/core@$VERSION" dist.integrity)"
if [ "$actual" != "$INTEGRITY" ]; then
  echo "Integritaet passt nicht: $actual" >&2
  exit 1
fi
mkdir pkg
tar xzf ./*.tgz -C pkg
node "$root/tools/build-phosphor-pack.mjs" "$work/pkg/package" "$out"
cp pkg/package/LICENSE "$out/LICENSE"
echo "Phosphor $VERSION nach $out geschrieben."
