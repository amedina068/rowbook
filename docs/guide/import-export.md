# Import and export

Move a table or a result to a file, or load a file into a database.

## Export

1. Open a table, or run a query.
2. Select **More** (`…`) at the top.
3. Select CSV, JSON, or SQL, and then a folder.

The file contains all the rows, not only the rows that you see. If the table has filters, the file contains only the rows that match.

## Import a CSV file

1. Open the table.
2. Select **More** (`…`), then **Import CSV…**.
3. Read the number of rows, and select **Import**.

The first line of the file must have the names of the columns. Rowbook skips a column that is not in the table, and tells you its name.

All the rows go in, or none. If a value is wrong, the message gives the number of the line.

## Import a SQL file

Press `⌘P` and select **Import a SQL file…**. Rowbook reads files from `pg_dump`, `mysqldump`, and `sqlite3 .dump`. It shows the first statements and asks before it runs them.

CAUTION: MySQL and MariaDB cannot undo a `CREATE TABLE`. If a SQL file fails in the middle, a part of it can stay in the database. Rowbook tells you when this happens.

## Limits

The file must use UTF-8, and its maximum size is 500 MB. A read-only connection refuses an import.
