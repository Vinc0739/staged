#!/usr/bin/env bash
# Löscht die am längsten unbenutzten Einträge des Actions-Caches, bis höchstens MAX_BYTES übrig sind.
# GitHub erlaubt als Grenze pro Repo erst 10 GB; diese Grenze hält den Cache darunter.
# Aufruf: prune-actions-cache.sh <owner/repo> <max_bytes>   Umgebung: DRY_RUN=1   Benötigt: gh
set -euo pipefail
repo=$1 max=$2

# "<id> <bytes>", am längsten unbenutzt zuerst.
list=$(gh api --paginate "repos/$repo/actions/caches?per_page=100&sort=last_accessed_at&direction=asc" \
  -q '.actions_caches[] | "\(.id) \(.size_in_bytes)"')
total=$(awk '{s+=$2} END{print s+0}' <<<"$list")
echo "before: $total bytes"
if [ "$total" -gt "$max" ]; then
  ids=$(awk -v t="$total" -v m="$max" 't>m {print $1; t-=$2}' <<<"$list")
  echo "delete: $(wc -l <<<"$ids") caches"
  if [ "${DRY_RUN:-0}" != 1 ]; then
    for id in $ids; do gh api -X DELETE "repos/$repo/actions/caches/$id" --silent; done
    total=$(awk -v t="$total" -v m="$max" '{ if (t>m) t-=$2 } END{print t}' <<<"$list")
  fi
fi
echo "after: $total bytes"
[ "$total" -le "$max" ] || [ "${DRY_RUN:-0}" = 1 ]
