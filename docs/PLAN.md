# Plan

## Goal

Rowbook is an open source, native database client for macOS. The experience of the user has priority over the number of features. If a feature makes a common task slower or less clear, Rowbook does not include it.

## Principles

[Tables](https://github.com/taylorotwell/tables), the spreadsheet app of Taylor Otwell, is the model for these principles. Its repository has no license, so Rowbook uses only the ideas, not the code.

1. **One list and one item.** The sidebar shows queries and tables. The rest of the window shows the item that is open.
2. **Nothing to save by hand, except data.** The app keeps queries and state. Only a change to the database needs a decision.
3. **A control appears when it is useful.** For example, Save appears with the first change.
4. **The files belong to the user.** A query is a `.sql` file.
5. **Finish the basics before new features.** A new feature must replace a step, not add one.

## What TablePlus does well

The source is the public site and the public documentation of TablePlus, read in December 2026. Rowbook uses no code, text, or image from TablePlus.

| Idea | Decision |
|---|---|
| It opens fast and has a native look | Keep |
| A change in the grid stays local until `⌘S` | Keep, and always show the SQL first |
| `⌘P` opens anything | Keep |
| Tabs, and a preview tab for one click | Remove. The sidebar is the list of open items. |
| Pages of 300 rows | Replace with continuous scroll |
| Safe modes for each connection, with six levels | Reduce to three: off, ask, read-only |
| The free version has a limit for tabs and filters | No limits |
| About 25 databases | Start with four, and do them well |
| Metrics, plugins, diagrams | Not in the first versions |
| AI in the app | No. An agent connects from outside through MCP. |

## Similar open source projects

These projects exist. A contribution to one of them is an alternative to this project.

| Project | Technology | License |
|---|---|---|
| [TablePro](https://github.com/TableProApp/TablePro) | Swift | AGPL-3.0 |
| [dbdelve](https://github.com/ShayanAbbas1/dbdelve) | Rust, GPUI | GPL-3.0 |
| [DBFlux](https://github.com/0xerwin1/dbflux) | Rust, GPUI | Apache-2.0 |
| [Rustable](https://github.com/RustableApp/Rustable) | Rust, egui | MIT |

Rowbook is different in its focus: a small surface, safe defaults, and a permissive license.

## Architecture

```
crates/core   No UI. Drivers, SQL generation, staged changes, connections, keychain.
crates/app    GPUI interface. Its only SQL is COMMIT and ROLLBACK.
```

- **GPUI with gpui-kit** draws with Metal on macOS. It gives a virtual table, a code editor, and accessibility.
- **Text protocol.** The drivers read all values as text from the server. As a result, a new or unusual type always shows correctly.
- **More than one session for each connection.** One session reads the tables and saves changes. Each query has its own session, so a slow query or an open transaction does not affect other work. A session opens when it is necessary.
- **A lost session opens again.** Rowbook repeats only its own reads. It never repeats a statement of the user.
- **Staged changes** use the primary key. A save reads the changed rows again in its transaction, and compares their text with the loaded text. PostgreSQL has no lock between the read and the statement for a deleted row, because the lock needs the `UPDATE` permission. A table without a primary key is read-only.
- **SSH** uses the `ssh` program of the system, so keys, agents, and `~/.ssh/config` work.
- **MCP** is the same program with the argument `mcp`. It opens its own read-only sessions. It has no path to write data: a suggestion is a saved query. If the user permits it, an agent can also manage the list of connections, but not the passwords or the sharing.

## Version 0.1: read and edit

- [x] Drivers for PostgreSQL, MySQL, MariaDB, and SQLite, with tests against real servers
- [x] Connections, keychain, TLS, SSH
- [x] Table list, continuous scroll, filters, sorting
- [x] Queries that save themselves
- [x] Switch between the databases of a server
- [x] Staged changes with undo, review, and one transaction
- [x] SQL editor with suggestions, more than one result, and cancel
- [x] Command palette, light and dark
- [ ] First run on a real Mac: menus, keychain, window buttons, scroll, fonts
- [x] SSH tunnel test against a real SSH server

## Version 0.2: daily use

- [x] Open the last table or query after a restart
- [x] Panel for the full value of one cell: long text and JSON
- [x] Copy rows as CSV, JSON, and SQL
- [x] Connect Claude, ChatGPT, and Codex with one click
- [x] Table structure: columns, indexes, and keys. View only.
- [x] Export a full table or result to a file
- [x] Import a CSV file or a `.sql` file. The user confirms each import.
- [x] Query history: find a statement that ran before
- [x] Go to the row of a foreign key
- [ ] Switch the schema without a new connection
- [x] Color for a connection, for example red for production
- [x] SSH servers in the URL and from `~/.ssh/config`
- [x] MCP server, so an agent can read the database. A write needs the approval of the user.
- [x] An agent can add, change, and remove connections, if the user permits it

## Version 0.3: distribution

- [ ] Signature and notarization. This needs an Apple Developer account.
- [ ] Universal binary, DMG, and Homebrew
- [ ] Updates in the app

## Later

- [ ] Change the structure of a table
- [ ] Import CSV
- [ ] From a row, show the rows of other tables that point to it, for example the orders of a customer
- [ ] More databases: DuckDB, Redis, SQL Server
