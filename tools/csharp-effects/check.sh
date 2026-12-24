#!/usr/bin/env bash
# Runs the reader on the twelve test programs and compares with the inventories in the repository.
# Each program is copied to a repository of its own, tagged v1: the inventory names that revision.
# Then changes the accounts program: moved lines keep the ids, a removed call loses its own only.
# And changes one method of the trips program in five ways: the order read there must change
# (tests/effect_order.rs reads the inventories written here).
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
copy couriers couriers
copy buses buses
copy stocks stocks
copy plots plots
copy accounts moved
find "$work/moved" -name '*.cs' -exec sed -i '1i // One line more.\n' {} +
copy accounts shorter
sed -i '/remote.AuditAsync/d' "$work/shorter/$handler"

# One method, changed: two writes swapped, a way out added, an await removed, two calls in a
# WhenAll, a write in a finally.
changes=(swapped leaves forgotten together finally)
books='/Task<string> Books/,/^    }/'
hold='await store.HoldAsync(seat, stop);'
charge='await bank.ChargeAsync(fare, stop);'
print='printer.Print(seat);'
change() { # name, what sed does in the method
  copy trips "trips.$1"
  sed -i "$books{
$2
}" "$work/trips.$1/Desk.cs"
  if cmp -s "$work/trips.$1/Desk.cs" "$fixtures/trips/Desk.cs"; then
    echo "trips.$1: nothing changed" >&2
    exit 1
  fi
}
copy trips trips
copy detours detours
copy retakes retakes
change swapped "s/$charge/@/; s/$print/$charge/; s/@/$print/"
change leaves "s/$print/if (fare > 900) { return \"dear\"; }\n        &/"
change forgotten "s/$hold/_ = store.HoldAsync(seat, stop);/"
change together "/$hold/d; s/$charge/await Task.WhenAll(store.HoldAsync(seat, stop), bank.ChargeAsync(fare, stop));/"
change finally "s/$hold/&\n        try {/; /$print/d; s/return \"booked\";/&\n        } finally { $print }/"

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
read_flow couriers couriers Couriers.csproj Couriers.Flow.Orders Couriers.Flow.Moves Couriers.Flow.Circles \
  & pids+=($!)
read_flow buses buses Buses.csproj Buses.Flow.Sends Buses.Flow.Buys Buses.Flow.Hurries Buses.Flow.Relays \
  Buses.Flow.Loses & pids+=($!)
read_flow stocks stocks Stocks.csproj Stocks.Desk.Reserves Stocks.Desk.Looks Stocks.Desk.Locks \
  Stocks.Desk.Doubts & pids+=($!)
plots=()
for e in Desk.Lends Desk.Keeps Desk.Rings Desk.Repeats Desk.Turns Cached.Moves Cached.Reads Cached.Takes \
  Cached.Marks Cached.Starts Cached.Holds Cached.Forces Cached.Mixes Cached.Slips Cached.Grows \
  Cached.Finds Cached.Picks Cached.Rests Cached.Labels Cached.Buys Tries.Lends \
  Tries.Keeps Tries.Rents Tries.Buys Tries.Sells Tries.Starts Calls.Opens Calls.Saves Calls.Hands; do
  plots+=("Plots.$e")
done
read_flow plots plots Plots.csproj "${plots[@]}" & pids+=($!)
trips=()
for e in Books Chooses Cleans Repeats Together Forgets Waits Hands Reads Commits Sends Twice; do
  trips+=("Trips.Desk.$e")
done
declared=$fixtures/trips.declared.json read_flow trips trips Trips.csproj "${trips[@]}" & pids+=($!)
detours=()
for e in Breaks Closes Returns Jumps Falls Rings Gathers Peeks Picks Retries Nests Names; do
  detours+=("Detours.Desk.$e")
done
read_flow detours detours Detours.csproj "${detours[@]}" & pids+=($!)
retakes=()
for e in Passes Moves Posts Settles Keeps Each Both Once Either; do
  retakes+=("Retakes.Desk.$e")
done
read_flow retakes retakes Retakes.csproj "${retakes[@]}" & pids+=($!)
for c in "${changes[@]}"; do
  read_flow "trips.$c" trips Trips.csproj Trips.Desk.Books & pids+=($!)
done
read_flow moved accounts "$app" "$entry" & pids+=($!)
read_flow shorter accounts "$app" "$entry" & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done

for name in accounts constructs layers parcels books couriers buses stocks plots trips detours retakes "${changes[@]/#/trips.}"; do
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
