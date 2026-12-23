# Tablero

A small, native database client for macOS. It is written in Rust and it is open source.

![A table with changes that are not saved](docs/images/light.png)

![A saved query and its results](docs/images/dark.png)

Tablero has three goals:

- **Simple.** One list, one bar, and your data. There are no tabs and no settings page.
- **Safe.** A change stays on your computer until you review its SQL and save it.
- **Complete.** It does the daily work well: find rows, correct them, and run SQL.

> Tablero is at version 0.1. Do not use it as your only tool for important data.

## Features

- PostgreSQL, MySQL, MariaDB, and SQLite
- Tables that load more rows when you scroll, with filters and sorting on the server
- Edit cells, add rows, and delete rows. One transaction saves all the changes.
- SQL editor with suggestions for tables, aliases, and columns
- Queries that save themselves. Each query is a plain `.sql` file, and its first line is its name.
- SSH tunnels that use your `~/.ssh/config`
- TLS with full certificate verification, if you select it

## Safety

- The passwords are in the macOS Keychain. The connection file does not contain them.
- The saved queries are files that only your user account can read. Do not write passwords in a query.
- Each changed row must match exactly one row in the database. If it does not, Tablero cancels the full transaction.
- By default, Tablero asks before SQL changes data. It always warns about `UPDATE` and `DELETE` without `WHERE`.
- A read-only connection also opens a read-only session on the server.
- Tablero has no telemetry. It connects only to your databases.

## Shortcuts

| Keys | Action |
|---|---|
| `⌘P` | Open a table, or run a command |
| `⌘T` | New query |
| `⌘↵` / `⌘⇧↵` | Run the statement at the cursor / all statements |
| `⌘F` | Filter |
| `↵` | Edit the cell |
| `⌘I` | Add a row |
| `⌫` | Delete the row, or keep it |
| `⌘Z` / `⌘⇧Z` | Undo / redo a change |
| `⌘S` | Review and save |
| `⌘[` | Go back to the previous table or query |

## Build

Install Rust from [rustup.rs](https://rustup.rs) and the Xcode command line tools. Then run:

```sh
cargo run -p tablero          # Run the app
scripts/bundle-macos.sh       # Make dist/Tablero.app
```

The app also runs on Linux. The developers use this for tests.

## Test

The tests need Docker for PostgreSQL, MySQL, and MariaDB. Without the variables, the tests use only SQLite.

```sh
eval "$(scripts/test-databases.sh)"
cargo test --workspace
```

## Design

[docs/PLAN.md](docs/PLAN.md) contains the goals, the architecture, and the next steps.

## License

[Apache-2.0](LICENSE). Tablero is an independent project. It has no relation to TablePlus.
