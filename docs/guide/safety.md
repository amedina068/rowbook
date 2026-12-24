# How Rowbook protects your data

Rowbook has no telemetry and no account. It connects only to your databases.

## Passwords

- The passwords are in the macOS Keychain. The connection file does not contain them.
- Each password belongs to one server address, so a changed file cannot send it to a different server.

## Changes

- A change stays on your computer until you review its SQL and save it.
- Each changed row must match exactly one row in the database. If it does not, Rowbook cancels the full transaction.
- By default, Rowbook asks before SQL changes data. It always warns about `UPDATE` and `DELETE` without `WHERE`.
- A read-only connection also opens a read-only session on the server.

## Files on your computer

- The saved queries are files that only your user account can read. Do not write passwords in a query.
- The query history is a file that only your user account can read. It does not keep a statement that sets a password. To remove it, use **Clear the query history…** in `⌘P`.

## Agents

An agent reads only the connections that you share, and it cannot change data. [Use Rowbook with an AI agent](agents.md#what-the-agent-can-read) explains the limits.

## Report a security problem

Do not open a public issue. Obey the [security policy](https://github.com/amedina068/rowbook/blob/main/SECURITY.md).
