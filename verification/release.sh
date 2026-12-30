#!/bin/sh
# Verify the committed source archive with no sibling application or build tree.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export SORCERY_REVISION=$(git rev-parse HEAD)
git archive --format=tar --output="$tmp/source.tar" "$SORCERY_REVISION"
mkdir "$tmp/engine"
cd "$tmp/engine"
tar -xf ../source.tar
python3 - <<'PY'
import hashlib
import os
import re
from pathlib import Path

root_files = {"CHANGELOG.md", ".github/workflows/ci.yml", ".github/workflows/release.yml", ".gitignore", "Cargo.lock", "Cargo.toml", "LICENSE", "NOTICE", "README.md", "RELEASE.md",
              "llms.txt", "cards/catalogue.json", "cards/printed.rs", "codegen/tests/composition.sh",
              "codegen/tests/compile_fail.py"}
types = {
    "benches": {".rs"},
    "codegen": {".rs", ".md"},
    "bindings": {".rs", ".toml", ".lock", ".html", ".ts"}, "docs": {".md"},
    "examples": {".rs", ".md", ".ts", ".json", ".toml", ".lock"}, "src": {".rs"}, "tests": {".rs", ".txt"},
    "spec": {".md", ".tsv", ".json"},
    "verification": {".lean", ".md", ".py", ".sh", ".json", ".txt", ".toml"},
}
fonts = {
    "examples/game/fonts/cinzel.woff2": "431825c121910546b354931857abcb97935ce85b4e919d5c0bd0bae274d5d045",
    "examples/game/fonts/enriqueta-400.woff2": "3a92ff8bbb00f3829fc1be19a9a430657c4dcd5c73b374447696cbce2959f637",
    "examples/game/fonts/enriqueta-700.woff2": "920a2e4269d5e7fdce76348fe7c819b57034bfac5b04e596a872b585823b1702",
    "examples/game/fonts/fantaisie-artistique.ttf": "59339564e6efe55b0403fc14744d0f6a5a31478c87e28dcf67ce27a1494b7f95",
}
special = {"examples/game/.gitignore", "examples/game/theme.css", "examples/game/lab.html",
           "examples/game/spectator.html", "examples/game/fonts/cinzel-OFL.txt",
           "examples/game/fonts/enriqueta-OFL.txt", "examples/game/fonts/fantaisie-artistique-OFL.txt",
           "verification/.gitignore", "verification/lean-toolchain"}
personal = re.compile(r"/(?:Users|home)/[^/\s]+/|[\w.+-]+@[\w.-]+\.[A-Za-z]{2,}\b|-----BEGIN [A-Z ]*PRIVATE KEY-----")
files = 0
for path in Path(".").rglob("*"):
    if path.is_symlink() or set(path.parts) & {".git", "target", ".lake", "vendor", "node_modules"}:
        raise SystemExit(f"Unexpected archive path {path}")
    if path.is_dir():
        continue
    if str(path) in fonts:
        if hashlib.sha256(path.read_bytes()).hexdigest() != fonts[str(path)]:
            raise SystemExit(f"Review changed font {path}")
        files += 1
        continue
    if str(path) not in root_files | special and path.suffix not in types.get(path.parts[0], set()):
        raise SystemExit(f"Review archive file {path}")
    text = path.read_text(encoding="utf-8")
    if str(path) == "examples/game/fonts/enriqueta-OFL.txt":
        text = text.replace("info" "@fontfuror.com", "")
    if "\x00" in text or personal.search(text):
        raise SystemExit(f"Review archive contents in {path}")
    files += 1
print(f"Checked {files} files at {os.environ['SORCERY_REVISION']}", flush=True)
PY

export CARGO_TARGET_DIR="$tmp/target"
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
cargo test --locked --doc
cargo run --locked --example codegen -- --check
cargo test --locked --example codegen
python3 -B codegen/tests/compile_fail.py
sh codegen/tests/composition.sh
cargo build --locked --features ecs-replay
rustdoc --edition=2024 --test docs/integration.md \
    --extern sorcery_engine="$CARGO_TARGET_DIR/debug/libsorcery_engine.rlib" \
    -L dependency="$CARGO_TARGET_DIR/debug/deps"
cargo run --locked --example stale_decision
cargo run --locked --example opening
python3 -B -m unittest discover -s verification
python3 -B verification/evidence.py --run --require-engine
cargo run --locked --features ecs-replay --example telemetry > "$tmp/opening.jsonl"
cargo run --locked --features ecs-replay --example telemetry > "$tmp/repeated.jsonl"
cmp "$tmp/opening.jsonl" "$tmp/repeated.jsonl"
python3 - "$tmp/opening.jsonl" <<'PY'
import json
import os
import sys
from pathlib import Path

header, *steps = map(json.loads, Path(sys.argv[1]).read_text().splitlines())
if header["schema"] != "sorcery-opening-v1" or header["revision"] != os.environ["SORCERY_REVISION"]:
    raise SystemExit("Wrong telemetry schema or source revision")
if [step["step"] for step in steps] != ["0", "1", "2"] or any(
    step["result"]["variant"] != "Advanced" for step in steps
):
    raise SystemExit("Unexpected opening transitions")
expected = [(0, "KeepHand", "Mulligan"), (1, "KeepHand", "Start"), (0, "AvatarPlaySite", "Main")]
for index, (step, (player, action, phase)) in enumerate(zip(steps, expected)):
    if (step["player"], step["input"]["variant"], step["snapshot"]["phase"]["variant"]) != (player, action, phase):
        raise SystemExit(f"Wrong player, action or resulting phase at step {index}")
    if step["input"] not in step["offers_before"][player]:
        raise SystemExit(f"Unadvertised opening action at step {index}")
    if index and steps[index - 1]["offers"] != step["offers_before"]:
        raise SystemExit(f"Opening offer discontinuity at step {index}")
    if [view["viewer"] for view in step["observations"]] != [0, 1]:
        raise SystemExit(f"Missing seat observation at step {index}")
print("Verified deterministic opening telemetry")
PY
