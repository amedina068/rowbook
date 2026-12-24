# Rowbook

A simple, beautiful, AI-first database GUI for Mac. It opens PostgreSQL, MySQL, MariaDB, and SQLite.

Claude, ChatGPT, and other agents can read the databases that you share. Only you can change the data.

[Site](https://rowbook.amedina.me) · [Docs](https://rowbook.amedina.me/docs) · [Download](https://github.com/amedina068/rowbook/releases/latest)

![A table with changes that are not saved](docs/images/light.png)

![A saved query and its results](docs/images/dark.png)

There are no tabs and no settings page. The sidebar has your tables and queries, and the rest of the window is your data.

> Rowbook is at version 0.1. Do not use it as your only tool for important data.

## Features

**Agents**

- An MCP server with read-only access to the connections that you share
- One click to connect Claude or ChatGPT
- An agent can suggest a query. It runs only when you run it.
- Agents never see a password

**Tables**

- Edit cells, add rows, and delete rows. One transaction saves all the changes.
- Filter and sort on the server, with continuous scroll
- Open the row behind a foreign key
- See columns, types, indexes, and foreign keys
- Read long text and JSON in a panel

**SQL**

- Suggestions for tables, columns, and aliases
- Queries that save themselves as `.sql` files, with names and a history
- A question before SQL changes data, and a warning for `UPDATE` and `DELETE` without `WHERE`

**Connections**

- SSH with your keys and your `~/.ssh/config`
- TLS with full certificate verification, if you select it
- Read-only connections, and a color for each one
- Passwords in the Keychain

**Files**

- Export to CSV, JSON, or SQL. Import CSV files and dumps from `pg_dump` or `mysqldump`.

## Install

You need a Mac with Apple silicon and macOS 12 or later.

1. Download `Rowbook.zip` from the latest [release](https://github.com/amedina068/rowbook/releases).
2. Unzip it, and move **Rowbook** to the Applications folder.
3. Open it. macOS blocks the app, because it does not have an Apple signature yet.
4. Open **System Settings > Privacy & Security**, and select **Open Anyway**.

Then paste the URL of a database, for example `postgres://user:password@db.example.com/shop`.

## Guide

- [Install](docs/guide/install.md)
- [Connect to a database](docs/guide/connect.md), also through SSH
- [Read and change tables](docs/guide/tables.md)
- [Write SQL](docs/guide/queries.md)
- [Import and export](docs/guide/import-export.md)
- [Use it with an AI agent](docs/guide/agents.md)
- [Safety](docs/guide/safety.md)
- [Keyboard shortcuts](docs/guide/shortcuts.md)

## Build

Install Rust from [rustup.rs](https://rustup.rs) and the Xcode command line tools. Then run:

```sh
cargo run -p rowbook          # Run the app
scripts/bundle-macos.sh       # Make dist/Rowbook.app
```

CAUTION: `cargo run` opens your real connections. For development, use an empty settings folder and the demo database:

```sh
python3 qa/demo.py /tmp/shop.db
ROWBOOK_CONFIG_DIR=$(mktemp -d) cargo run -p rowbook
```

Do not copy your own `connections.json` to this folder. It has the same IDs, so it uses the same passwords in the keychain.

The app also runs on Linux. The developers use this for tests. On Ubuntu, install these packages first:

```sh
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libxcb1-dev
```

## Test

The tests need Docker for PostgreSQL, MySQL, and MariaDB. Without the variables, the tests of the servers do nothing and show `ok`.

```sh
eval "$(scripts/test-databases.sh)"
cargo test --workspace
cargo test -p rowbook-core --lib agents     # Only the tests with this name
scripts/test-ssh.sh           # Test the SSH tunnel. This needs sshd.
```

[qa/README.md](qa/README.md) explains how to start isolated copies of the app for manual tests.

## Design

[docs/PLAN.md](docs/PLAN.md) contains the goals, the architecture, and the next steps.

## Contribute

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to report a bug and how to open a pull request. For a security problem, obey [SECURITY.md](SECURITY.md). [CHANGELOG.md](CHANGELOG.md) lists the changes of each version.

## License

[Apache-2.0](LICENSE). Rowbook is an independent project. It has no relation to TablePlus.
