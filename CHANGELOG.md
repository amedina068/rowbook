# Changelog

This file lists the changes that a user can see.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html). Before version 1.0, a minor version can break something.

## [Unreleased]

## [0.2.0] - 2026-12-31

### Added

- If another program changed the same row while you edited it, a save stops and shows both values. Before, the save replaced the other value without a message.

## [0.1.0] - 2026-12-23

This is the first version. The app does not have an Apple signature yet, so macOS blocks the first start. The [install guide](https://rowbook.amedina.me/docs/install) tells you how to open it.

### Added

- PostgreSQL, MySQL, MariaDB, and SQLite
- Tables with continuous scroll, filters, and sorting
- Edits that stay on your computer until you review the SQL. One transaction saves them.
- SQL editor with suggestions, queries that save themselves, names for queries, and a history
- The structure of a table: columns, indexes, and foreign keys
- Export to CSV, JSON, and SQL. Import of CSV and `.sql` files.
- SSH servers, TLS with full verification, and passwords in the keychain
- Read-only access for AI agents through MCP. With your permission, an agent can also manage the connections.

[Unreleased]: https://github.com/amedina068/rowbook/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/amedina068/rowbook/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/amedina068/rowbook/releases/tag/v0.1.0
