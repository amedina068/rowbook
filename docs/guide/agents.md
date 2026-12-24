# Use Rowbook with an AI agent

Rowbook contains an [MCP](https://modelcontextprotocol.io) server, so Claude, ChatGPT, or another agent can read your databases. No database is shared by default.

## Connect Claude or ChatGPT

1. Select **Connect Claude or ChatGPT** below the list of connections, or in the **File** menu.
2. Select **Connect** for your app. Then quit that app and open it again.
3. Turn on each database that you want to share.
4. Ask, for example, "List my databases in Rowbook".

For Claude Code, select **Copy command** and paste the command in a terminal:

```sh
claude mcp add --scope user rowbook -- /Applications/Rowbook.app/Contents/MacOS/rowbook mcp
```

Any other MCP client can start the same program with the argument `mcp`.

## What the agent can do

| Tool | What it does |
|---|---|
| `list_connections` | Lists the connections that you share |
| `list_tables` | Lists the tables of a connection |
| `describe_table` | Gives the columns and the structure of a table |
| `run_query` | Runs one read-only statement |
| `suggest_query` | Puts a query in your list, with the title "Agent: …" |

The agent cannot change data. A suggested query runs only if you run it, and Rowbook always asks before it changes data.

## Let the agent manage connections

By default, an agent cannot change your list of connections. To permit it, turn on **Let agents manage connections** in the same dialog. Then you can ask, for example, "Add the database of this project to Rowbook".

- The agent can add a connection. It can change or remove only a connection that you share.
- The agent never sees a password, and it cannot save one. Type the password in Rowbook.
- A new connection is not shared. Turn it on in the dialog if you want the agent to read it.
- The agent cannot lower the TLS setting, remove SSH, or stop the question before changes. It also cannot remove a read-only connection.
- If the agent removes a connection, its settings and queries go to the folder `removed`, next to the settings of Rowbook. If the agent changes the address, a copy of the old settings goes there. The old password is removed.

CAUTION: Before you type a password in a connection that an agent added or changed, read the host.

## What the agent can read

CAUTION: The agent sends the rows that it reads to its own service. Do not share a database with private data if you do not trust this service.

The agent uses the database user of the connection. It can read **every database that this user can read**, not only the one that you selected. A read-only session also cannot stop each function that a server offers. For important data, use a database user that has only the `SELECT` permission.

If you change the server, the user, or the database of a connection, Rowbook stops sharing it. Turn it on again if you want to share the new one.

Any program that runs with your user account can also start `rowbook mcp` or change the settings files of Rowbook. The switches limit agents that use only MCP. They do not limit an agent that can run commands on your computer.
