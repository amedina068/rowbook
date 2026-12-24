# How Rowbook protects your data

Rowbook has no account and no telemetry. It connects only to your databases.

## Changes

- Edits in a table stay on your Mac until you read the SQL and save.
- One transaction saves them. If a changed row does not match exactly one row in the database, Rowbook cancels the transaction.
- If another program changed the same cell while you edited, Rowbook stops and shows both values.
- Rowbook asks before SQL changes data, unless you turn this off for a connection. An `UPDATE` or `DELETE` without `WHERE` always gets a warning.
- A read-only connection is also read-only on the server.

## Passwords

Passwords are in the macOS Keychain. Each one belongs to one server address, so a changed settings file cannot send it to a different server.

## Files on your Mac

Queries and the query history are plain text that only your user account can read. The history skips statements that set a password. Queries are saved as you type them, so do not put passwords there.

## Agents

Agents read only the connections that you share, in read-only sessions. [The limits](agents.md#what-the-agent-can-read) are important if you have private data.

## Report a security problem

Do not open a public issue. The [security policy](https://github.com/amedina068/rowbook/blob/main/SECURITY.md) has a private channel.
