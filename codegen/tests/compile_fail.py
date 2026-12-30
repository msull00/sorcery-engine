"""Compile invalid declarations against the real, offline code generator."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


# Keep a single intentional mistake per build. The matched diagnostic guards
# against unrelated build failures accidentally satisfying a negative case.
CASES = [
    ("site", "Here.lure_adjacent(Minion).once_on_your_turn()",
     "Here.pull_adjacent(Minion).once_on_your_turn()", "no method named `pull_adjacent`"),
    ("magic", "target(WaterSite).pull_adjacent(AbovegroundUnit)",
     "target(Target::Unit).pull_adjacent(AbovegroundUnit)",
     "expected `PullSite`, found `Target`"),
    ("magic", "target(WaterSite).pull_adjacent(AbovegroundUnit)",
     "target(WaterSite).pull_adjacent(WaterSite)", "expected `PullSubject`, found `PullSite`"),
    ("magic", "instruction.untargeted() => FullyHealBothAvatars",
     "instruction.target(Target::None) => FullyHealBothAvatars", "target requires a subject"),
    ("magic", "spell().look(YourSpellbook, 7)", "spell().look(YourHand, 7)",
     "expected `YourSpellbook`, found `YourHand`"),
    ("magic", "ally.may_step();", "unbound_ally.may_step();", "cannot find value `unbound_ally`"),
    ("magic", "instruction.untargeted() => FullyHealBothAvatars",
     "instruction.untargeted().target(Target::Unit) => FullyHealBothAvatars",
     "no method named `target`"),
    ("minion", "aim: paragraph => Tap.projectile(4);",
     "aim: paragraph => Tap.projectile(4); aim: paragraph => Tap.projectile(5);",
     "the name `aim` is defined multiple times"),
    ("minion", "aim: paragraph => Tap.projectile(4);",
     "aim: second_sentence => Tap.projectile(4);", "missing sentence boundary"),
]


def check(engine):
    return subprocess.run(
        ["cargo", "check", "--locked", "--offline", "--example", "codegen"],
        cwd=engine, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        env=dict(os.environ, CARGO_TARGET_DIR=str(engine / "target"),
                 CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0"),
    )


def main():
    root = Path(__file__).resolve().parents[2]
    with tempfile.TemporaryDirectory() as work:
        engine = Path(work)
        for directory in ["src", "benches", "codegen", "examples", "cards", "spec"]:
            shutil.copytree(root / directory, engine / directory)
        for name in ["Cargo.toml", "Cargo.lock"]:
            shutil.copy(root / name, engine / name)
        baseline = check(engine)
        if baseline.returncode:
            raise SystemExit(baseline.stdout)
        for kind, original, invalid, diagnostic in CASES:
            path = engine / "codegen" / "dsl" / "cards" / f"{kind}.rs"
            source = path.read_text()
            if source.count(original) != 1:
                raise SystemExit(f"stale compile-fail fixture: {original}")
            path.write_text(source.replace(original, invalid))
            result = check(engine)
            path.write_text(source)
            if not result.returncode or diagnostic not in result.stdout:
                raise SystemExit(f"expected {diagnostic} for {invalid}\n{result.stdout}")
            print(f"rejected {invalid}")


if __name__ == "__main__":
    main()
