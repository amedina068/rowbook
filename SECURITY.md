# Security policy

## Supported versions

Only the latest release gets security corrections.

## Report a problem

Do not open a public issue for a security problem. A public report helps attackers before a correction exists.

1. Open the **Security** tab of this repository.
2. Select **Report a vulnerability**.
3. Give the version, the steps, and the effect. Use fake data.

Only the maintainer can read the report. One person maintains Rowbook, so an answer can take some days. After the correction, the advisory becomes public and gives you credit, if you want it.

## What is in scope

- A password that leaves the keychain, or that goes to a different server
- A connection that does not obey its TLS setting
- A statement that changes data without the question that the user expects, or on a read-only connection
- An agent that uses only MCP and reads a database that the user did not share, writes data, or gets a password
- A file, a URL, or a value from a database that runs code or SQL on its own

## What is not in scope

- A program that already runs with your user account. It can read the same files as Rowbook. For example, an agent that can run commands on your computer can change the settings files.
- The permissions of the database user. Rowbook cannot limit a user on the server.
- The first warning of macOS, because the app does not have an Apple signature yet

[The guide](docs/guide/safety.md) tells how Rowbook protects your data.
