# Use Rowbook with an AI agent

Ask Claude or ChatGPT about your data, and skip pasting the schema into a chat. You choose what an agent can read through [MCP](https://modelcontextprotocol.io), and only you can change data.

Rowbook shares nothing by default.

## Connect Claude or ChatGPT

1. Select **Connect Claude or ChatGPT** below the list of connections.
2. Select **Connect** for your app. Then quit that app and open it again.
3. Turn on the connections to share.
4. Ask a question about your data, such as "Which customers have late orders in the shop database?"

For Claude Code, run:

```sh
claude mcp add --scope user rowbook -- /Applications/Rowbook.app/Contents/MacOS/rowbook mcp
```

Other MCP clients can start the same program with the argument `mcp`.

## What the agent can do

| Tool | Result |
|---|---|
| `list_connections` | The connections that you share |
| `list_tables` | The tables of a connection |
| `describe_table` | The columns and the structure of a table |
| `run_query` | The rows from one read-only statement |
| `suggest_query` | A query in your list, with the title "Agent: …" |

A suggested query runs only when you run it. If it changes data, Rowbook asks first.

## Let the agent manage connections

Turn on **Let agents manage connections** in the same dialog. Then "Add the database of this project to Rowbook" works.

This permission is off by default, and it has limits:

- The agent can add connections. It can change or remove only the ones that you share.
- It never sees or saves a password. You type the password in Rowbook.
- A connection that it adds is not shared until you turn it on.
- It cannot lower the TLS setting, remove SSH, or turn off the question before changes. It also cannot remove a read-only connection.
- When it removes a connection, the settings and queries go to the folder `removed`, next to the settings of Rowbook. When it changes an address, a copy of the old settings goes there. In both cases, Rowbook deletes the saved password.

CAUTION: Before you type a password in a connection that an agent added or changed, read the host.

## What the agent can read

CAUTION: The agent sends the rows that it reads to its provider. Do not share private data with a provider that you do not trust.

The agent signs in as the database user of the connection. It can read **every database that this user can read**, not only the one that you selected. A read-only session also cannot block every function that a server offers. For important data, create a database user that has only the `SELECT` permission.

If you change the server, the user, or the database of a connection, sharing turns off.

These limits apply to agents that use only MCP. An agent that can run commands on your Mac can also change the settings files of Rowbook.
