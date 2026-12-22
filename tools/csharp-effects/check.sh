#!/usr/bin/env bash
# Runs the reader on the two test programs and compares with the inventories in the repository.
# Each program is copied to a repository of its own, tagged v1: the inventory names that revision.
# With --update, writes the inventories instead.
set -euo pipefail
cd "$(dirname "$0")/../.."
fixtures=tests/fixtures/effects
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dotnet build tools/csharp-effects --configuration Release --verbosity quiet --nologo

read_program() { # name, project, entries...
  local name=$1 project=$2 repo="$work/$1" entries=()
  shift 2
  for e in "$@"; do entries+=(--entry "$e"); done
  cp -r "$fixtures/$name" "$repo"
  local git=(git -C "$repo" -c core.autocrlf=false -c user.name=Keel -c user.email=tests@example.invalid
    -c commit.gpgsign=false -c tag.gpgsign=false)
  "${git[@]}" init -q
  "${git[@]}" add -A
  "${git[@]}" commit -q -m demo
  "${git[@]}" tag v1
  dotnet tools/csharp-effects/bin/Release/net10.0/csharp-effects.dll "$repo/$project" \
    "${entries[@]}" --commit v1 --program "$name" --out "$work/$name.effects.json"
}

read_program accounts src/Accounts.App/Accounts.App.csproj Accounts.AccountHandler.CreateAsync
read_program constructs Constructs.csproj Constructs.Flow.Run Constructs.Flow.Catches
for name in accounts constructs; do
  if [ "${1:-}" = --update ]; then
    cp "$work/$name.effects.json" "$fixtures/$name.effects.json"
  else
    diff -u "$fixtures/$name.effects.json" "$work/$name.effects.json"
    echo "$name: the inventory is the one in the repository"
  fi
done
