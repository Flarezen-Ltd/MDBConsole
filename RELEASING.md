# Releasing MDBConsole

A release is a git tag. Pushing it builds the binaries and publishes them on GitHub Releases, which is
where the installer (`install.sh`) and the in-app updater (Settings → Panel updates) get them from.

1. **Write the notes.** In `CHANGELOG.md` rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` and add a fresh empty `## [Unreleased]` above it. Write for users: what they can now do, what changed, what was fixed. Update the compare links at the bottom.
2. **Bump the version** in `crates/mdbpanel/Cargo.toml` (and run `cargo build` so `Cargo.lock` follows).
3. **Check it:** `cargo test -p mdbpanel`, `cd web && pnpm exec tsc --noEmit && pnpm lint`, and `scripts/release-notes.sh X.Y.Z` prints the notes.
4. **Commit and tag:**
   ```bash
   git commit -am "Release vX.Y.Z"
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin main vX.Y.Z
   ```
5. **Watch the workflow** (`gh run list`). It refuses to publish when the tag does not match the crate version or `CHANGELOG.md` has no section for it. It takes about 15 minutes (two static builds).
6. **Verify:** the release page shows the notes, `install.sh` plus both binaries and their `.sha256` files; on a test server Settings → Panel updates → Check shows the new version and its changelog.

Pre-releases: tag `vX.Y.Z-rc1`. They are published as pre-releases and the in-app updater ignores them.

If a release is bad, publish a fixed patch version. Installed panels can go back with `mdbpanel rollback && systemctl restart mdbpanel`; don't delete or move published tags.

## Versioning

`MAJOR.MINOR.PATCH`: patch = fixes only, minor = new features that keep working setups working, major = anything that needs action from the user when updating.
