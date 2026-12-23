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
- Change to another database of the server at the top of the sidebar
- SQL editor with suggestions for tables, aliases, and columns
- Queries that save themselves. Each query is a plain `.sql` file, and its first line is its name.
- A panel for long text and JSON
- Go from a foreign key to its row
- Copy rows as text, CSV, JSON, or `INSERT`
- Remote servers through SSH. Tablero uses your keys and your `~/.ssh/config`.
- A color for each connection, for example red for production
- An MCP server, so an AI agent can read the databases that you share
- TLS with full certificate verification, if you select it

## Connect to a server

Paste a URL. It can also contain an SSH server:

```
postgres://user:password@db.example.com/shop?sslmode=verify-full
postgres+ssh://deploy@server.example.com/user:password@127.0.0.1/shop
```

The database name is optional. Without it, choose a database at the top of the sidebar. Tablero opens the same database the next time.

In the second URL, `127.0.0.1` is the address of the database from the SSH server. You can also select a server from your `~/.ssh/config` in **More options**.

Tablero signs in to SSH with your keys, not with a password. If the server is new, connect to it one time with `ssh` in a terminal. Then accept its key.

## Use it with an AI agent

`tablero mcp` is an [MCP](https://modelcontextprotocol.io) server. No connection is shared by default.

1. Edit a connection, and open **More options**.
2. Turn on **Let an AI agent read this database (MCP)**.
3. Select **Copy setup command**. Run this command in a terminal to add Tablero to Claude Code.

For a different agent, configure the program `/Applications/Tablero.app/Contents/MacOS/tablero` with the argument `mcp`.

The agent can list the tables, describe a table, and run one read-only statement at a time. It cannot change data. It can suggest a query, which appears in your list with the title "Agent: …". The query runs only if you run it, and Tablero always asks before it changes data.

CAUTION: The agent sends the rows that it reads to its own service. Do not share a database with private data if you do not trust this service.

A read-only session cannot stop each function that a server offers. For important data, use a database role that has only the `SELECT` permission.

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
| `⌘T` | New query. The **SQL** button does the same. |
| `⌘K` | Switch database |
| `⌘↵` / `⌘⇧↵` | Run the statement at the cursor / all statements |
| `⌘F` | Filter. The first filter searches in all columns. |
| `⌘⇧F` | Search the list of tables and queries. `↓` and `↵` open a result. |
| `↵` | Edit the cell |
| `Space` | Show the full value. In this panel, `↵` keeps the text and `⇧↵` adds a line. |
| `⌘↵` in a table | Go to the row that a foreign key names |
| `⇧↑` / `⇧↓` | Select more rows |
| `⌘C` | Copy the cell or the rows |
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
scripts/test-ssh.sh           # Test the SSH tunnel. This needs sshd.
```

[qa/README.md](qa/README.md) explains how to start isolated copies of the app for manual tests.

## Design

[docs/PLAN.md](docs/PLAN.md) contains the goals, the architecture, and the next steps.

## License

[Apache-2.0](LICENSE). Tablero is an independent project. It has no relation to TablePlus.
