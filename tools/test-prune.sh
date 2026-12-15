#!/usr/bin/env bash
# Selbsttest für prune-r2.sh mit einem Platzhalter-`aws`: 6 Objekte zu 1000 Bytes, behalten <= 3500.
set -euo pipefail
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
cat >"$d/aws" <<'STUB'
#!/usr/bin/env bash
case " $* " in
  *list-objects-v2*) for i in 1 2 3 4 5 6; do printf '2026-12-0%sT00:00:00+00:00\t1000\tk%s\n' "$i" "$i"; done ;;
  *delete-objects*) echo "$*" | sed 's/.*file:\/\///; s/ .*//' | xargs cat | jq -r '.Objects[].Key' >>"$STUB_LOG"
    [ -z "${STUB_FAIL:-}" ] || echo '{"Errors":[{"Key":"k1","Code":"AccessDenied","Message":"nein"}]}' ;;
esac
STUB
chmod +x "$d/aws"
here=$(dirname "$0")
export PATH="$d:$PATH" S3_ENDPOINT=http://x STUB_LOG="$d/log"; : >"$d/log"
"$here/prune-r2.sh" b 3500 | tail -1 | grep -q 'after: 3000'
[ "$(sort "$d/log" | tr '\n' ' ')" = "k1 k2 k3 " ]   # oldest three go
: >"$d/log"; DRY_RUN=1 "$here/prune-r2.sh" b 3500 >/dev/null; [ ! -s "$d/log" ]
# Ein Fehler beim Löschen darf nicht als Erfolg durchgehen.
if STUB_FAIL=1 "$here/prune-r2.sh" b 3500 >/dev/null; then echo "Fehler beim Löschen nicht erkannt"; exit 1; fi
echo ok
