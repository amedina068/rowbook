# Make a release

A tag makes a release. The workflow `release.yml` tests the app, builds it on macOS, and publishes it on GitHub.

## Select the version

| Change | Before 1.0 | From 1.0 |
|---|---|---|
| It breaks something: settings, files, or the MCP tools | Minor | Major |
| New function | Minor | Minor |
| Correction | Patch | Patch |

## Procedure

1. Make a branch, for example `chore/release-0.2.0`.
2. Change `version` in the `[workspace.package]` section of `Cargo.toml`. Then run `cargo check`, so that `Cargo.lock` gets the new version.
3. In `CHANGELOG.md`, move the entries of `## [Unreleased]` to a new section, for example `## [0.2.0] - 2027-01-15`. Also update the links at the end of the file.
4. Make sure that the notes are correct: `scripts/release-notes.py 0.2.0`.
5. Open the pull request `chore: release 0.2.0`, and merge it after CI passes.
6. Tag the merge commit:

   ```sh
   git switch main && git pull
   git tag -a v0.2.0 -m "Rowbook 0.2.0"
   git push origin v0.2.0
   ```

7. Wait for the workflow. Then download `Rowbook.zip` from the release, and open the app on a Mac.

The workflow stops if the tag, `Cargo.toml`, and `CHANGELOG.md` do not have the same version, or if the commit is not in `main`.

CAUTION: Do not move or reuse a tag. If a release is bad, publish a new patch version.

## Make sure that a download is correct

Each release has `Rowbook.zip.sha256`:

```sh
shasum -a 256 -c Rowbook.zip.sha256
```

If the repository is public, the release also has an attestation. It proves that this repository built the file:

```sh
gh attestation verify Rowbook.zip --repo amedina068/rowbook
```
