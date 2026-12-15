#!/usr/bin/env bash
# Setzt Einstellungen, Rulesets und Variablen des GitHub-Repositorys nach dem Stand im Repo.
# Mehrfach ausführbar. Aufruf: tools/github-setup.sh [owner/repo]   Benötigt: gh (angemeldet, Admin).
#
# Rulesets: .github/rulesets/*.json (main: nur per PR, ci-ok Pflicht, Squash, kein Force-Push;
# release-tags: v*-Tags nur durch Admins). Bei privaten Repos im kostenlosen Plan lehnt GitHub
# Rulesets ab; dann nach dem Umschalten auf öffentlich erneut ausführen.
# PR_TESTS wird nur bei öffentlichem Repo auf true gesetzt (Actions-Minuten sind dann frei).
set -euo pipefail

repo="${1:-$(gh repo view --json nameWithOwner -q .nameWithOwner)}"
dir="$(cd "$(dirname "$0")/.." && pwd)"
visibility="$(gh api "repos/$repo" -q .visibility)"
fail=0
echo "Repository: $repo ($visibility)"

step() { printf '%-50s' "$1"; }
ok() { echo "ok"; }
warn() { echo "nicht gesetzt: $1"; fail=1; }

step "Allgemeine Einstellungen"
gh api -X PATCH "repos/$repo" --silent \
  -f description="Notiz-App für den Desktop mit eingebauter Git-Sicherung." \
  -F has_wiki=false -F has_projects=false -F has_discussions=false -F has_issues=true \
  -F allow_squash_merge=true -F allow_merge_commit=false -F allow_rebase_merge=false \
  -f squash_merge_commit_title=PR_TITLE -f squash_merge_commit_message=PR_BODY \
  -F delete_branch_on_merge=true -F allow_update_branch=true -F allow_auto_merge=false \
  && ok || warn "PATCH repos/$repo"

step "Themen"
gh api -X PUT "repos/$repo/topics" --silent \
  -f 'names[]=notes' -f 'names[]=markdown' -f 'names[]=git' -f 'names[]=rust' \
  -f 'names[]=gpui' -f 'names[]=desktop-app' && ok || warn "topics"

step "Dependabot-Warnungen und -Sicherheitsupdates"
{ gh api -X PUT "repos/$repo/vulnerability-alerts" --silent \
  && gh api -X PUT "repos/$repo/automated-security-fixes" --silent; } && ok || warn "dependabot"

step "Private Meldung von Sicherheitslücken"
gh api -X PUT "repos/$repo/private-vulnerability-reporting" --silent && ok || warn "private reporting"

step "Secret Scanning mit Push-Schutz"
gh api -X PATCH "repos/$repo" --silent --input - <<'JSON' && ok || warn "secret scanning (bei privaten Repos kostenpflichtig)"
{"security_and_analysis":{"secret_scanning":{"status":"enabled"},"secret_scanning_push_protection":{"status":"enabled"}}}
JSON

# Der Name eines Rulesets ist der Dateiname; die Datei muss denselben Namen tragen.
# Alle Seiten, und nur Rulesets des Repositorys selbst (keine geerbten der Organisation).
if ! existing="$(gh api --paginate "repos/$repo/rulesets?includes_parents=false" -q '.[] | "\(.id) \(.name)"')"; then
  echo "Rulesets lassen sich nicht auflisten; übersprungen."; fail=1; existing=""
  skip_rulesets=1
fi
for file in "$dir"/.github/rulesets/*.json; do
  name="$(basename "$file" .json)"
  step "Ruleset $name"
  [ -z "${skip_rulesets:-}" ] || { echo "übersprungen"; continue; }
  if ! grep -Eq "^[[:space:]]*\"name\":[[:space:]]*\"$name\"" "$file"; then
    warn "$file trägt nicht den Namen \"$name\""; continue
  fi
  ids="$(awk -v n="$name" '{id=$1; $1=""; sub(/^ /, "")} $0 == n {print id}' <<<"$existing")"
  case "$(grep -c . <<<"$ids")" in
    0) gh api -X POST "repos/$repo/rulesets" --silent --input "$file" && ok || warn "ruleset $name" ;;
    1) gh api -X PUT "repos/$repo/rulesets/$ids" --silent --input "$file" && ok || warn "ruleset $name" ;;
    *) warn "mehrere Rulesets heißen \"$name\" ($(tr '\n' ' ' <<<"$ids")); bitte von Hand bereinigen" ;;
  esac
done

step "Variable PR_TESTS"
if [ "$visibility" = "public" ]; then
  gh variable set PR_TESTS --repo "$repo" --body true && ok || warn "PR_TESTS"
elif [ "$(gh variable get PR_TESTS --repo "$repo" 2>/dev/null)" = "true" ]; then
  # Bei privaten Repos kosten die Tests Actions-Minuten; abschalten ist eine bewusste Entscheidung.
  warn "PR_TESTS=true bei privatem Repo; Tests kosten Minuten (abschalten: gh variable set PR_TESTS --body false)"
else
  echo "übersprungen (Repo ist nicht öffentlich)"
fi

[ "$fail" = 0 ] && echo "Fertig." || { echo "Fertig, mit Lücken (siehe oben)."; exit 1; }
