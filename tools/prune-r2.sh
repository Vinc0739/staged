#!/usr/bin/env bash
# Löscht die ältesten Objekte eines R2/S3-Buckets, bis höchstens MAX_BYTES übrig sind.
# Aufruf: prune-r2.sh <bucket> <max_bytes>   Umgebung: S3_ENDPOINT, DRY_RUN=1
# Exit 1, wenn der Bucket danach noch größer als MAX_BYTES ist.
set -euo pipefail
bucket=$1 max=$2
aws=(aws --endpoint-url "${S3_ENDPOINT:?}" --region auto)

list=$(mktemp)
# "<LastModified> <Size> <Key>", älteste zuerst. sccache-Schlüssel enthalten keine Leerzeichen.
"${aws[@]}" s3api list-objects-v2 --bucket "$bucket" --output text \
  --query 'Contents[].[LastModified,Size,Key]' | { grep -v '^None' || true; } | tr '\t' ' ' | sort >"$list"

total=$(awk '{s+=$2} END{print s+0}' "$list")
echo "before: $total bytes"
if [ "$total" -gt "$max" ]; then
  # Schlüssel der ältesten Objekte, deren Löschen die Summe auf $max bringt
  awk -v t="$total" -v m="$max" 't>m {print $3; t-=$2}' "$list" >"$list.del"
  echo "delete: $(wc -l <"$list.del") objects"
  if [ "${DRY_RUN:-0}" != 1 ]; then
    # delete-objects nimmt bis zu 1000 Schlüssel pro Aufruf
    split -l 1000 "$list.del" "$list.chunk."
    for c in "$list".chunk.*; do
      jq -Rn '{Objects: [inputs | {Key: .}], Quiet: true}' <"$c" >"$c.json"
      # Mit Quiet meldet delete-objects nur Fehler; der Exit-Code bleibt trotzdem 0.
      out=$("${aws[@]}" s3api delete-objects --bucket "$bucket" --delete "file://$c.json" --output json)
      if [ -n "$out" ] && jq -e '(.Errors // []) | length > 0' <<<"$out" >/dev/null; then
        echo "delete-objects meldet Fehler:"; jq -r '.Errors[] | "\(.Key): \(.Code) \(.Message)"' <<<"$out"
        exit 1
      fi
    done
    total=$(awk -v t="$total" 'NR==FNR{d[$1]=1;next} {if(!($3 in d)) s+=$2} END{print s+0}' "$list.del" "$list")
  fi
fi
echo "after: $total bytes"
[ "$total" -le "$max" ] || [ "${DRY_RUN:-0}" = 1 ]
