---
name: release-notes
description: Write release notes from the git history
---
Write release notes for version $ARGUMENTS.

1. Find the last tag with `git describe --tags --abbrev=0`, then read `git log <tag>..HEAD`.
2. Keep what users notice. Leave out refactors, tests and version bumps.
3. Group into Added, Changed and Fixed. One plain sentence each, starting with what the user can now do.
4. Put the result at the top of `CHANGELOG.md`, creating it if needed.
