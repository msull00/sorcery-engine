# GitHub releases

After the checks below, run **Actions → Release → Run workflow** on
`main` and enter a version such as `v0.2.0` or `v0.2.0-rc.1`. The workflow
runs the Lean comparisons on the tip of `main`, then tags that commit and
publishes it. If Lean fails, nothing is published. Pushing a version tag
yourself also triggers this. Tags with a suffix become GitHub prereleases.
Regular CI does not run Lean.

The workflow groups commits since the previous version tag, appends GitHub's
generated release notes, and commits the grouped changes to
[CHANGELOG.md](CHANGELOG.md) on `main`. Allow the workflow to finish before
starting another release. Retry with the same tag to fill in a missing
release or changelog entry. Existing release notes are preserved.

## Before a release

Review changes to the [catalogue](cards/catalogue.json) and the generated
Rust tables before sharing a build. The engine contains the input data and
[compiler](codegen/README.md) needed to reproduce those tables.

Publication to the crates.io registry is disabled.

Run `./verification/release.sh` from the Git checkout to verify **HEAD**
(uncommitted changes are excluded). It unpacks a clean Git archive in a
temporary directory and runs archive hygiene checks, `cargo doc`, compiler
and composition checks, doctests, the replay-enabled evidence and Codex
suites, Lean comparisons, and deterministic opening telemetry checks.
Set `CARGO_NET_OFFLINE=true` to use cached Rust dependencies.

Review the archive contents manually as well. The scan cannot identify all
personal information, establish provenance or confirm distribution rights.

For a smaller temporary build, run
`CARGO_PROFILE_DEV_OPT_LEVEL=s CARGO_PROFILE_DEV_STRIP=symbols ./verification/release.sh`.
This retains development assertions and trades compilation time for disk space.
