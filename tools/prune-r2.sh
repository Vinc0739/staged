#!/usr/bin/env bash
# Delete the oldest objects of an R2/S3 bucket until at most MAX_BYTES remain.
# usage: prune-r2.sh <bucket> <max_bytes>   env: S3_ENDPOINT, DRY_RUN=1
# Exit 1 if the bucket is still larger than MAX_BYTES afterwards.
set -euo pipefail
bucket=$1 max=$2
aws=(aws --endpoint-url "${S3_ENDPOINT:?}" --region auto)

list=$(mktemp)
# "<LastModified> <Size> <Key>", oldest first. sccache keys contain no spaces.
"${aws[@]}" s3api list-objects-v2 --bucket "$bucket" --output text \
  --query 'Contents[].[LastModified,Size,Key]' | { grep -v '^None' || true; } | tr '\t' ' ' | sort >"$list"

total=$(awk '{s+=$2} END{print s+0}' "$list")
echo "before: $total bytes"
if [ "$total" -gt "$max" ]; then
  # keys of the oldest objects whose removal brings the total down to $max
  awk -v t="$total" -v m="$max" 't>m {print $3; t-=$2}' "$list" >"$list.del"
  echo "delete: $(wc -l <"$list.del") objects"
  if [ "${DRY_RUN:-0}" != 1 ]; then
    # delete-objects takes up to 1000 keys per call
    split -l 1000 "$list.del" "$list.chunk."
    for c in "$list".chunk.*; do
      jq -Rn '{Objects: [inputs | {Key: .}], Quiet: true}' <"$c" >"$c.json"
      "${aws[@]}" s3api delete-objects --bucket "$bucket" --delete "file://$c.json" >/dev/null
    done
    total=$(awk -v t="$total" 'NR==FNR{d[$1]=1;next} {if(!($3 in d)) s+=$2} END{print s+0}' "$list.del" "$list")
  fi
fi
echo "after: $total bytes"
[ "$total" -le "$max" ] || [ "${DRY_RUN:-0}" = 1 ]
