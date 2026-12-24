# Features and test steps

On Linux, use `Ctrl` where this file says `⌘`. The demo database is a shop with customers, products, and orders.

## F-01 Connect

1. Start the app. The connection form or the list of connections appears.
2. Paste `sqlite://` and the path of the demo database. The form fills its fields.
3. Select **Connect**. The list of tables appears.
4. Paste a URL with an incorrect host or file, and connect. A clear error appears in the form.
5. Paste `postgres+ssh://deploy@server/user:password@127.0.0.1/shop`. **More options** opens with the SSH server.

## F-02 Manage connections

1. Select the connection name at the bottom of the sidebar. Go back to the list.
2. Open the "…" menu of a connection. Edit it: change its name and its color.
3. Remove a connection. The app asks first.

## F-02b Switch database (PostgreSQL, MySQL, and MariaDB)

1. Connect to a server without a database name. If the server has more than one, the sidebar shows the list of databases.
2. Select a database. Its tables appear, and its name is at the top of the sidebar.
3. Select **SQL**, write a query without a database name, and run it. It uses this database.
4. Press `⌘K`, type a part of another name, and press `↵`. The query stays open and now uses the other database.
5. Edit a cell and do not save it. Change to another database. The app asks first.
6. In MySQL, run `use other_database` in a query. The bar shows **Uses other_database**, and each question shows it also.

## F-03 Read a table

1. Select a table. Its rows and the number of rows appear.
2. Scroll down in `orders`. More rows load.
3. Select a column header. The rows change their order.
4. Open `empty_table`. The app says that the table is empty.
5. Press `⌘⇧F`, type a part of a name, and press `↓` and `↵`. The table opens.

## F-04 Filter

1. Press `⌘F`, type a word, and press `↵`. The rows with this word in any column appear.
2. Select a column and an operator, and type a value. Press `↵`.
3. Add a second filter. Remove both.
4. Right-click a cell. Select **Show only this value**.
5. Press `Esc` in the filter. All rows appear, and the table has the focus.

## F-05 Change data

1. Press `↵` on a cell, type a value, and press `↵`. The cell has a color, and **Save…** appears.
2. Add a row with `⌘I`. Delete a row with `⌫`. Undo with `⌘Z`.
3. Press `⌘S`. The app shows the SQL. Select **Save**. The rows load again with the new values.
4. Change a value and close the window. The app asks before it loses the change.
5. Open `logs`. It has no primary key, so it is read-only, and the app says so.
6. Change a cell and do not save it. Change the same cell with another program, for example `sqlite3`. Press `⌘S` and select **Save**. The app shows both values and saves nothing.
7. Select **Keep editing** and undo the change. The cell shows the value of the other program.

## F-06 Full value

1. Select a cell in `customers.settings` and press `Space`. A panel shows the JSON.
2. Move to a different cell. The panel shows its value.
3. Change the text in the panel, then select a different cell. The change waits for **Save…**.
4. Press `Esc` while you type in the panel. The old value returns.
5. Press `↵` while you type in the panel. The text stays, and the table has the focus. `⇧↵` adds a line.

## F-07 Rows

1. Select a cell. Press `⇧↓` two times. Three rows are selected.
2. Press `⌘C`. Right-click for CSV, JSON, and INSERT.
3. Press `⌫`. The rows wait for deletion. One `⌘Z` restores all of them.

## F-08 Foreign key

1. In `orders`, select a cell in `customer_id`. Press `⌘↵`. The customer appears.
2. Press `⌘[`. The orders return.

## F-08b Structure

1. Open `orders`. Press `⌘D`, or select the structure icon at the top. The columns, their types, and the indexes appear.
2. Select a name under **Refers to**. That table opens with its rows.
3. Go back to `orders`. Press `Esc`. The rows return.
4. Change a cell and do not save it. Open and close the structure. The change is still there.

## F-08c Export to a file

1. Open `orders`. Select **More** (`…`) at the top, then **Export as CSV…**. Select a folder. A message shows the number of rows and the name of the file.
2. Add a filter and export again. The file has only the rows that match the filter.
3. Run a query that returns more than 10,000 rows. Export the result as JSON. The file has all the rows.
4. Export a large table. The bottom of the sidebar shows the number of rows. Select **Stop**. There is no new file.

## F-08d Query history

1. Run three different queries. Press `⌘Y` (`Ctrl+Shift+Y` on Linux). The newest query is first, with its age and its result.
2. Type two words of an old query. Press Enter. The query opens, but it does not run.
3. Run `CREATE USER x IDENTIFIED BY 'y'`. This statement does not appear in the history.
4. Press `⌘P` and select **Clear the query history…**. After you confirm, the history is empty.

## F-08e Import a file

1. Open `orders`. Select **More** (`…`), then **Import CSV…**. Select a file that has the column names in its first line. The app shows the number of rows and asks before it adds them.
2. Import a file with a wrong value in its last row. The message has the number of the line. The table has no new rows.
3. Import a file with a column that is not in the table. The question has the name of that column, because the app skips it.
4. Press `⌘P` and select **Import a SQL file…**. Select a file from `pg_dump`, `mysqldump`, or `sqlite3 .dump`. The question shows the first statements. After the import, the new tables are in the list.
5. Start a long import and close the window. The app asks before it stops the import.
6. Use a read-only connection. The app refuses the import and gives the cause.

## F-09 Queries

1. Press `⌘T`. Type `select * from ord`. The app suggests table names.
2. Press `⌘↵`. The result appears.
3. Type `delete from logs` and run it. The app warns, because there is no `WHERE`.
4. Write two statements with `;`. Press `⌘⇧↵`. Both results appear.
5. Run a slow query. The list shows that it runs. Cancel it. The result says **Stopped**.
6. Leave the query and return. The text is there. Its first line is its name in the list.
7. Select the title at the top, type a name, and press `↵`. The list shows the name, and the first line of the SQL is a comment with it. `Esc` keeps the old name. A double-click in the list and **Rename query** in its menu do the same.

## F-10 Commands

1. Press `⌘P`. Type a part of a table name or of a command. Press `↵`.
2. Use **Switch light and dark**.

## F-11 Agent access (MCP)

1. Go back to the list of connections. Select **Connect Claude or ChatGPT**, and turn on the switch of a connection.
2. Run the app with `ROWBOOK_CONFIG_DIR=<config>` and the argument `mcp`. It speaks JSON-RPC on stdin and stdout.
3. The tools are `list_connections`, `list_tables`, `describe_table`, `run_query`, `suggest_query`, `add_connection`, `update_connection`, and `remove_connection`.
4. `run_query` reads rows, and it refuses each change.
5. `suggest_query` adds a query to the list in the app. The query does not run.
6. Turn off the agent access. The next call fails.
7. Call `add_connection`. It fails until you turn on **Let agents manage connections**. Then the new connection is in the list, and it is not shared.
8. Change the host of a shared connection with `update_connection`. The sharing stops.
9. Call `remove_connection`. The connection goes to the folder `removed` in the folder of the settings.
