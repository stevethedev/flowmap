# Changesets

A changeset is a short note committed with a change; it becomes that change's entry in `CHANGELOG.md` and in the app's
"What's new" when it offers the update.

```sh
npm ci --ignore-scripts   # once, at the repository root
npm run changeset
```

Pick the bump and write a summary for someone using Flowmap. Flowmap is pre-1.0, so `minor` is a feature and `patch` a
fix. Skip it for refactors, tests or tooling no one using the app or the CLI will notice.

## Releasing

1. Merge changes with changesets into `main`.
2. The bot opens a "Version Packages" pull request. It bumps `package.json`, then `scripts/sync-version.mjs` sets the
   same version in `Cargo.toml` (every crate inherits it), `Cargo.lock`, `crates/flowmap-app/tauri.conf.json` and
   `package-lock.json`, and `CHANGELOG.md` gets the notes.
3. Merging it tags the release (`scripts/tag-release.mjs`). `.github/workflows/release.yml` waits for main's CI run on the
   tagged commit to pass (`scripts/ci-passed.mjs`), makes one **draft** GitHub release (`scripts/release-draft.mjs`), and builds signed installers into it on four
   runners: macOS on Apple silicon and on Intel (each packs its own native `tsc`), Linux and Windows.
4. Publish the draft once the run's `check-release` job passes (`scripts/release-check.mjs`): it is still a draft, and
   its `latest.json` offers the update on every platform. The app looks for updates in the latest _published_ release,
   so publishing earlier leaves the platforms still building without the update. If a build fails, re-run the failed
   jobs; they upload into the same draft.

The bot needs **Settings → Actions → General → Allow GitHub Actions to create and approve pull requests**.

### Signing

The app checks every update against the public key in `crates/flowmap-app/tauri.conf.json` (`plugins.updater`) before
it installs it. The release builds sign with the matching private key, from two repository secrets:

- `TAURI_SIGNING_PRIVATE_KEY`: the contents of the private key file.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: its password.

Without them the release still builds, but unsigned and without `latest.json`, so no one is offered it. A lost key
cannot be replaced for installed copies: they trust only the key they were built with, so they would need a manual
reinstall.

### By hand

```sh
GITHUB_TOKEN="$(gh auth token)" npm run release:version
git add -A && git commit -m "chore: version packages"
git tag "v$(node -p "require('./package.json').version")"
git push && git push --tags
```

The changelog looks up commits on GitHub, so it needs a token.
