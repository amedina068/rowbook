# Contribute to Rowbook

Thank you for your time. This guide tells you how to report a problem, run the app, and open a pull request.

The [code of conduct](CODE_OF_CONDUCT.md) applies to all the spaces of the project.

## Before you write code

- **Bug:** open an issue with the bug form. Give the steps that show the problem.
- **Small correction:** open a pull request. An issue is not necessary.
- **New feature:** open an issue first. Read the principles in [docs/PLAN.md](docs/PLAN.md). A new feature must replace a step, not add one.
- **Security problem:** do not open an issue. Obey [SECURITY.md](SECURITY.md).

CAUTION: Do not put passwords, real connection URLs, or real data in an issue, a test, or a screenshot.

## Run the app

[README.md](README.md#build) gives the packages that you need. Then use an empty settings folder and the demo database, so the app does not open your real connections:

```sh
python3 qa/demo.py /tmp/shop.db
ROWBOOK_CONFIG_DIR=$(mktemp -d) cargo run -p rowbook
```

## Find the code

| Folder | Content |
|---|---|
| `crates/core` | Drivers, SQL, staged changes, connections, keychain, and the MCP server. No interface. |
| `crates/app` | The interface, with GPUI |
| `qa` | Manual tests with an isolated copy of the app |
| `docs/guide` | The user guide. GitHub and the site show the same files. |
| `site` | The site. [site/README.md](site/README.md) explains how to run it. |
| `docs/PLAN.md` | Goals, principles, architecture, and next steps |

Put logic in `crates/core`, because its tests do not need a window.

## Test your change

Write a test that fails before the change and passes after it. Then run the checks that CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
eval "$(scripts/test-databases.sh)"       # This needs Docker
cargo test --workspace --locked
```

Without the second-to-last command, the tests of the servers do nothing and show `ok`.

If you change the interface, also try it in light and dark mode, and only with the keyboard.

## Open a pull request

1. Make a branch from `main`, for example `fix/empty-filter`.
2. Keep one topic in each pull request. A small pull request gets a faster review.
3. Give it a title in the [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) format. CI makes sure that the title is correct.
4. If a user can see the change, add a line to `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md).
5. If the interface changes, add a screenshot. Use the demo database.
6. Fill in the template. Tell what you tested and what you did not test.

| Type | Use |
|---|---|
| `feat` | A new function for the user |
| `fix` | A correction |
| `docs` | Only documents |
| `perf`, `refactor`, `test` | Code without a new function |
| `build`, `ci`, `chore`, `style`, `revert` | The project, not the app |

Add `!` after the type for a change that breaks something, for example `feat!: use a new settings folder`.

One person maintains Rowbook, so an answer can take some days.

## Use of AI tools

You can use AI tools. You are responsible for each line that you send: read it, test it, and be able to explain it. Do not send code that has a license that is not compatible with Apache-2.0.

## Writing style

Use short sentences and simple words in documents, in messages of the app, and in commits. Tell the user what happened and what to do next.

## License

Your contribution uses the [Apache-2.0](LICENSE) license, as section 5 of the license says. There is no other agreement to sign.
