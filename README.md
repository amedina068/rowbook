# Rowbook

A small, native database client for macOS. It is written in Rust and it is open source.

[Site](https://rowbook.amedina.me) · [Docs](https://rowbook.amedina.me/docs) · [Download](https://github.com/amedina068/rowbook/releases/latest)

![A table with changes that are not saved](docs/images/light.png)

![A saved query and its results](docs/images/dark.png)

Rowbook has three goals:

- **Simple.** One list, one bar, and your data. There are no tabs and no settings page.
- **Safe.** A change stays on your computer until you review its SQL and save it.
- **Complete.** It does the daily work well: find rows, correct them, and run SQL.

> Rowbook is at version 0.1. Do not use it as your only tool for important data.

## Features

- PostgreSQL, MySQL, MariaDB, and SQLite
- Tables that load more rows when you scroll, with filters and sorting on the server
- Edit cells, add rows, and delete rows. One transaction saves all the changes.
- Change to another database of the server at the top of the sidebar
- SQL editor with suggestions for tables, aliases, and columns
- Queries that save themselves. Select the title to give a query a name. Each query is a plain `.sql` file, and its name is a comment in the first line.
- A panel for long text and JSON
- Go from a foreign key to its row
- See the structure of a table: columns, types, indexes, and foreign keys
- Copy rows as text, CSV, JSON, or `INSERT`
- Find a query that you ran before. The history opens the query, but it does not run it.
- Export a full table or a full result to a CSV, JSON, or SQL file
- Import a CSV file into a table, or run a `.sql` file, for example from `pg_dump` or `mysqldump`
- Remote servers through SSH. Rowbook uses your keys and your `~/.ssh/config`.
- A color for each connection, for example red for production
- An MCP server, so an AI agent can read the databases that you share
- TLS with full certificate verification, if you select it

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
