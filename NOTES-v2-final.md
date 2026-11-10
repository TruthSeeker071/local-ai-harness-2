# Version 2 final step: notes

Task: README for version 2, docs/USER_GUIDE.md, local app bundle (ad-hoc) with a smoke run, em dash sweep, remove merged v2/* branches, final test counts.

## Done
- Read V2_DESIGN.md, README (still version 1's), RELEASING.md, APP_CONTRACT.md, release-mac.sh. No earlier attempt of this step existed.

## Next
1. Bundle build with `--features e2e` (smoke run), then a normal build for dist/.
2. README rewrite, USER_GUIDE.md.
3. Em dash grep, branch cleanup, final test runs, commit.

## Findings
- Starting point: main at c1839b8, about 12 GB free, target/ is 5.8 GB (debug only).
