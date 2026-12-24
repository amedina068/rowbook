# Rowbook

A small, native database client for macOS. It is written in Rust and it is open source.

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

1. Download `Rowbook.zip` from the latest [release](https://github.com/amedina068/rowbook/releases). If there is no release yet, use the last successful run in [Actions](https://github.com/amedina068/rowbook/actions).
2. Unzip it, and move **Rowbook** to the Applications folder.
3. Open it. macOS blocks the app, because it does not have an Apple signature yet.
4. Open **System Settings > Privacy & Security**, and select **Open Anyway**.

After an update, macOS can ask again for access to the keychain.

## Connect to a server

Paste a URL. It can also contain an SSH server:

```
postgres://user:password@db.example.com/shop?sslmode=verify-full
postgres+ssh://deploy@server.example.com/user:password@127.0.0.1/shop
```

The database name is optional. Without it, choose a database at the top of the sidebar. Rowbook opens the same database the next time.

In the second URL, `127.0.0.1` is the address of the database from the SSH server. You can also select a server from your `~/.ssh/config` in **More options**.

Rowbook signs in to SSH with your keys, not with a password. If the server is new, connect to it one time with `ssh` in a terminal. Then accept its key.

## Use it with an AI agent

Rowbook contains an [MCP](https://modelcontextprotocol.io) server. No database is shared by default.

1. Select **Connect Claude or ChatGPT** below the list of connections, or in the **File** menu.
2. Select **Connect** for your app. Then quit that app and open it again.
3. Turn on each database that you want to share.
4. Ask, for example, "List my databases in Rowbook".

For Claude Code, select **Copy command** and paste the command in a terminal:

```sh
claude mcp add --scope user rowbook -- /Applications/Rowbook.app/Contents/MacOS/rowbook mcp
```

Any other MCP client can start the same program with the argument `mcp`.

The agent can list the tables, describe a table, and run one read-only statement at a time. It cannot change data. It can suggest a query, which appears in your list with the title "Agent: …". The query runs only if you run it, and Rowbook always asks before it changes data.

### Let the agent manage connections

By default, an agent cannot change your list of connections. To permit it, turn on **Let agents manage connections** in the same dialog. Then you can ask, for example, "Add the database of this project to Rowbook".

- The agent can add a connection. It can change or remove only a connection that you share.
- The agent never sees a password, and it cannot save one. Type the password in Rowbook.
- A new connection is not shared. Turn it on in the dialog if you want the agent to read it.
- The agent cannot lower the TLS setting, remove SSH, or stop the question before changes. It also cannot remove a read-only connection.
- If the agent removes a connection, its settings and queries go to the folder `removed`, next to the settings of Rowbook. If the agent changes the address, a copy of the old settings goes there. The old password is removed.

CAUTION: Before you type a password in a connection that an agent added or changed, read the host.

### What the agent can read

CAUTION: The agent sends the rows that it reads to its own service. Do not share a database with private data if you do not trust this service.

The agent uses the database user of the connection. It can read **every database that this user can read**, not only the one that you selected. A read-only session also cannot stop each function that a server offers. For important data, use a database user that has only the `SELECT` permission.

If you change the server, the user, or the database of a connection, Rowbook stops sharing it. Turn it on again if you want to share the new one.

Any program that runs with your user account can also start `rowbook mcp` or change the settings files of Rowbook. The switches limit agents that use only MCP. They do not limit an agent that can run commands on your computer.

## Safety

- The passwords are in the macOS Keychain. The connection file does not contain them. Each password belongs to one server address, so a changed file cannot send it to a different server.
- The saved queries are files that only your user account can read. Do not write passwords in a query.
- The query history is a file that only your user account can read. It does not keep a statement that sets a password. To remove it, use **Clear the query history** in `⌘P`.
- Each changed row must match exactly one row in the database. If it does not, Rowbook cancels the full transaction.
- By default, Rowbook asks before SQL changes data. It always warns about `UPDATE` and `DELETE` without `WHERE`.
- A read-only connection also opens a read-only session on the server.
- Rowbook has no telemetry. It connects only to your databases.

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
| `⌘Y` | Find a query that you ran before |
| `⌘D` | Show the structure of the table, or its rows |
| `⌘↵` in a table | Go to the row that a foreign key names |
| `⇧↑` / `⇧↓` | Select more rows |
| `⌘C` | Copy the cell or the rows |
| `⌘I` | Add a row |
| `⌫` | Delete the row, or keep it |
| `⌘Z` / `⌘⇧Z` | Undo / redo a change |
| `⌘S` | Review and save |
| `⇥` / `⇧⇥` in a cell | Keep the text, and go to the next / previous cell |
| `esc` in a filter | Remove the filters |
| `⌘[` | Go back to the previous table or query |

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
