# Contributing

## Development checks

Building needs Rust and Node (npm), because `build.rs` builds the web UI in `web/`.
Run the tests from the repository root:

```sh
cargo test
```

Check formatting, lint all targets with warnings as errors, and typecheck the web UI:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
(cd web && npm run typecheck)
```

The hooks in `.pre-commit-config.yaml` run all of these except the tests,
plus whitespace, end-of-file, YAML, TOML, and large-file checks.
Install them with [prek](https://github.com/j178/prek) (or pre-commit) and run them on everything:

```sh
prek install
prek run --all-files
```

Commit messages must be conventional commits (`feat: ...`, `fix(web): ...`).
git-cliff builds the release notes from them, and a `commit-msg` hook rejects other messages.

## Releasing

Releases are built by [cargo-dist](https://axodotdev.github.io/cargo-dist/) in `.github/workflows/release.yml`
when a `vX.Y.Z` tag is pushed. It builds `dk`, `docket`, and `docket-update` for macOS and Linux
on arm64 and x86_64, publishes them with the shell installer to a GitHub Release, and then
downloads each archive again to check its checksum and run it.

1. Decide on the new version, `vX.Y.Z`.
2. Set `version` in `Cargo.toml` to `X.Y.Z` and update `Cargo.lock`:

   ```sh
   cargo update --workspace
   ```

3. Add the release notes to the top of `CHANGELOG.md`:

   ```sh
   git-cliff --unreleased --tag vX.Y.Z --prepend CHANGELOG.md
   ```

   Read them and edit where a commit message makes a poor note.
   The GitHub Release takes its text from this section.

4. Run the development checks, then commit:

   ```sh
   git add Cargo.toml Cargo.lock CHANGELOG.md
   git commit -m "chore: release vX.Y.Z"
   ```

5. Tag that commit and push both:

   ```sh
   git tag vX.Y.Z
   git push origin HEAD
   git push origin vX.Y.Z
   ```

After changing `dist-workspace.toml` or `.github/build-setup.yml`, run `dist generate`
to regenerate `release.yml` instead of editing it by hand.
Pull requests run `dist plan` as a check of that configuration.
