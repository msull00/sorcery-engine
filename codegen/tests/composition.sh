#!/bin/sh
# Exercise the actual generated tables in an isolated engine with the existing turn helpers.
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
engine="$work/sorcery-engine"
mkdir -p "$engine/tests"
cp -R src benches examples codegen Cargo.* "$engine/"
cp cards/catalogue.json "$work/input.json"
python3 - "$work/input.json" <<'PY'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
cards = json.loads(path.read_text())
by_name = {card["name"]: card for card in cards}
by_name["House Arn Bannerman"]["text"] += "\n".join([
    "", "Genesis → Draw a site.", by_name["Lilith"]["text"], "Deathrite → Draw a spell."
])
# Reverse independent instructions to catch a lost keyword or hook.
entry = ["Ward", "Stealth", "Lance, Lance, Lance", "Genesis → Draw a site.",
         by_name["Flametongue Newt"]["text"]]
for name, clauses in [("Hellhounds", entry), ("Ghoul", reversed(entry))]:
    assert not by_name[name]["text"]
    by_name[name]["keywords"].update(ward=True, stealth=True, lance=True, lanceCount=3)
    by_name[name]["text"] = "\n".join(clauses)
assert not by_name["Autumn Unicorn"]["text"]
by_name["Autumn Unicorn"]["text"] = by_name["Lilith"]["text"].replace(
    "summon it here.", "you may summon it here."
)
for name, subject in [
    ("Snow Leopard", "an Undead or Beast"),
    ("Amazon Warriors", "both Undead and Beast"),
    ("Ogre Goons", "a non-Undead minion"),
    ("Swamp Buffalo", "a minion that's neither Undead nor Beast"),
]:
    assert not by_name[name]["text"]
    by_name[name]["text"] = by_name["Lilith"]["text"].replace("a minion,", subject + ",")
assert not by_name["Penitent Knight"]["text"]
by_name["Penitent Knight"]["text"] = (
    "At the end of your turn, untap all allies here, then if no enemies are nearby, this gains Stealth."
    "\nWhenever this minion takes damage, it leaves a Foot Soldier token behind."
)
by_name["Autumn Unicorn"]["text"] += (
    "\nDeathrite → Reveal your next three spells, then summon all Foot Soldiers "
    "from among them to this site. Put the rest on the bottom in a random order."
)
by_name["Seven-League Boots"]["text"] = "Bearer has Movement +4."
by_name["Seven-League Boots"].setdefault("script", {})["bearerKeywords"] = [{"movement": 4}]
by_name["Dream-Quest"]["text"] = (
    "An allied minion falls asleep and is disabled until hurt. "
    "At the start of your next turn, if it's still asleep, you may wake it up "
    "to search your spellbook for a minion and put it into your hand."
)
path.write_text(json.dumps(cards))
# Generate the alternate continuous table separately. The production evidence
# ledger is keyed to the real catalogue and must never attest to these cards.
bonus = by_name["House Arn Bannerman"]["text"].splitlines()[0]
control = by_name["Pied Piper of Hameln"]["text"]
for name, lines in [("Bosk Troll", [bonus, control]), ("Brown Bears", [control, bonus])]:
    assert not by_name[name]["text"]
    by_name[name]["text"] = "\n".join(lines)
assert by_name["Wild Boars"]["subtypes"] == ["Beast"]
by_name["Wild Boars"]["subtypes"].append("Undead")
assert not by_name["Steppe"]["text"]
by_name["Steppe"].update(
    text="(A)(E) — May transform into a Beast. Place flooded Rubble underneath.",
    attack=3, defence=3,
)
by_name["Seven-League Boots"]["text"] += (
    "\nSacrifice Seven-League Boots → This turn, bearer's next Fire spell requires no threshold and costs (2) less to cast."
)
by_name["Army of the Dead"]["text"] = "Whenever this Army takes damage, it leaves a Foot Soldier token behind."
aura = by_name["Entangle Terrain"]
aura["text"] = aura["text"].replace("Lasts 3", "Lasts 1")
path.with_name("layers.json").write_text(json.dumps(cards))
PY
# Both synthetic inputs must stay outside the production evidence join.
cargo run --locked --offline --example codegen -- --effects --input "$work/input.json" --out "$engine"
cargo run --locked --offline --example codegen -- --cards --input "$work/layers.json" --out "$engine"
cat tests/catalog_minion_turn_choices.rs \
    codegen/tests/fixtures/composition.rs > "$engine/tests/composition.rs"
cat tests/catalog_zone_choices.rs \
    codegen/tests/fixtures/delayed.rs > "$engine/tests/delayed.rs"
CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --manifest-path "$engine/Cargo.toml" --test composition --test delayed -- composed_card
