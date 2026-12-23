#!/usr/bin/env bash
# Runs the reader on the five test programs and compares with the inventories in the repository.
# Each program is copied to a repository of its own, tagged v1: the inventory names that revision.
# Then changes the accounts program: moved lines keep the ids, a removed call loses its own only.
# With --update, writes the inventories first.
set -euo pipefail
cd "$(dirname "$0")/../.."
fixtures=tests/fixtures/effects
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dotnet build tools/csharp-effects --configuration Release --verbosity quiet --nologo

copy() { # program, directory
  cp -r "$fixtures/$1" "$work/$2"
}

read_flow() { # directory, program, project, entries...
  local repo="$work/$1" out="$work/$1.effects.json" program=$2 project=$3 entries=()
  shift 3
  for e in "$@"; do entries+=(--entry "$e"); done
  if [ -n "${declared:-}" ]; then entries+=(--declared "$declared"); fi
  local git=(git -C "$repo" -c core.autocrlf=false -c user.name=Keel -c user.email=tests@example.invalid
    -c commit.gpgsign=false -c tag.gpgsign=false)
  "${git[@]}" init -q
  "${git[@]}" add -A
  "${git[@]}" commit -q -m demo
  "${git[@]}" tag v1
  dotnet tools/csharp-effects/bin/Release/net10.0/csharp-effects.dll "$repo/$project" \
    "${entries[@]}" --commit v1 --program "$program" --out "$out"
}

ids() {
  grep '"id":' "$1"
}

app=src/Accounts.App/Accounts.App.csproj
handler=src/Accounts.Core/AccountHandler.cs
entry=Accounts.AccountHandler.CreateAsync
copy accounts accounts
copy constructs constructs
copy layers layers
copy parcels parcels
copy parcels undeclared
copy books books
copy accounts moved
find "$work/moved" -name '*.cs' -exec sed -i '1i // One line more.\n' {} +
copy accounts shorter
sed -i '/remote.AuditAsync/d' "$work/shorter/$handler"

# Independent of one another: at the same time.
pids=()
read_flow accounts accounts "$app" "$entry" & pids+=($!)
read_flow constructs constructs Constructs.csproj \
  Constructs.Flow.Run Constructs.Flow.Catches Constructs.Flow.Shares Constructs.Flow.Borrows \
  Constructs.Flow.Walks \
  & pids+=($!)
read_flow layers layers src/Layers.App/Layers.App.csproj \
  Layers.Flow.Saves Layers.Flow.Retries Layers.Flow.Relays Layers.Flow.Publishes Layers.Flow.Doubts \
  & pids+=($!)
declared=$fixtures/parcels.declared.json \
  read_flow parcels parcels Parcels.csproj Parcels.Flow.Calls Parcels.Flow.Arrives & pids+=($!)
read_flow undeclared parcels Parcels.csproj Parcels.Flow.Calls Parcels.Flow.Arrives & pids+=($!)
read_flow books books Books.csproj Books.Flow.Asks Books.Flow.Doubts Books.Shelves.Moves & pids+=($!)
read_flow moved accounts "$app" "$entry" & pids+=($!)
read_flow shorter accounts "$app" "$entry" & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done

for name in accounts constructs layers parcels books; do
  if [ "${1:-}" = --update ]; then
    cp "$work/$name.effects.json" "$fixtures/$name.effects.json"
  fi
  diff -u "$fixtures/$name.effects.json" "$work/$name.effects.json"
  echo "$name: the inventory is the one in the repository"
done
if cmp -s "$work/accounts.effects.json" "$work/moved.effects.json"; then
  echo "moved: the lines did not move" >&2
  exit 1
fi
diff <(ids "$work/accounts.effects.json") <(ids "$work/moved.effects.json")
echo "moved lines: the same ids"
diff <(ids "$work/accounts.effects.json" | grep -v AuditAsync) <(ids "$work/shorter.effects.json")
echo "a call removed: its ids gone, the others the same"
if ids "$work/undeclared.effects.json" | grep -vxF -f <(ids "$work/parcels.effects.json"); then
  echo "undeclared: the ids above are lost when calls are declared" >&2
  exit 1
fi
echo "calls declared: every id without them is still there"

# What the reader refuses, with exit code 1 and nothing written.
refused() { # message, directory, options...
  local want=$1 repo="$work/$2" said code=0
  shift 2
  local out="$work/refused.$BASHPID.json"
  said=$(dotnet tools/csharp-effects/bin/Release/net10.0/csharp-effects.dll "$repo/$app" "$@" \
    --out "$out" 2>&1) || code=$?
  if [ "$code" != 1 ] || [[ "$said" != *"$want"* ]] || [ -e "$out" ]; then
    echo "expected a refusal: $want (exit $code)" >&2
    echo "$said" >&2
    return 1
  fi
  echo "refused: $want"
}
refused_file() { # message, what one declared call holds
  local file="$work/declared.$BASHPID.json"
  echo "{\"format\": 1, \"calls\": [$2]}" > "$file"
  app=Parcels.csproj refused "$1" parcels --entry Parcels.Flow.Arrives --declared "$file"
}
hears='"place": "Parcels.Board.AnnounceAsync > ?HearAsync#1", "quote": "listener.HearAsync(news)"'
mail='"to": ["Parcels.Mail.HearAsync"]'
echo "// Not committed." >> "$work/shorter/$handler"
pids=()
refused_file "calls[0].to[1]: no method Parcels.Nobody.HearAsync" \
  "{$hears, \"to\": [\"Parcels.Mail.HearAsync\", \"Parcels.Nobody.HearAsync\"], \"why\": \"x\"}" & pids+=($!)
refused_file "calls[0].to[0]: several methods are named Parcels.Ledger.HearAsync" \
  "{$hears, \"to\": [\"Parcels.Ledger.HearAsync\"], \"why\": \"x\"}" & pids+=($!)
refused_file "calls[0].from: no method Parcels.Nobody.Calls" \
  "{$hears, \"from\": \"Parcels.Nobody.Calls\", $mail, \"why\": \"x\"}" & pids+=($!)
refused_file "calls[1]: declared twice" \
  "{$hears, $mail, \"why\": \"x\"}, {$hears, $mail, \"why\": \"y\"}" & pids+=($!)
refused_file "calls[0].why: no reason given" "{$hears, $mail, \"why\": \" \"}" & pids+=($!)
refused_file "calls[0].to: no method given" "{$hears, \"to\": [], \"why\": \"x\"}" & pids+=($!)
refused_file "'too'" "{$hears, $mail, \"why\": \"x\", \"too\": 1}" & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done
pids=()
refused "no method Accounts.Nothing" accounts --entry Accounts.Nothing & pids+=($!)
refused "more than 5 calls and paths" moved --entry "$entry" --max-calls 5 & pids+=($!)
refused "tracked files have changes" shorter --entry "$entry" & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done
