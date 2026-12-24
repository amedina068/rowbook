# Import and export

Export a full table or result, load a CSV file, or run a dump.

## Export

Open a table or run a query. Then open **More** (`…`) and select CSV, JSON, or SQL.

You get every row, not only the rows that are loaded. If the table has filters, you get the rows that match.

## Import a CSV file

Open the table, then select **More** (`…`) and **Import CSV…**. Rowbook shows the number of rows before it writes them.

The first line must contain the column names. Rowbook skips the columns that the table does not have, and lists them.

If one value is wrong, no row goes in, and the error gives you the line number.

## Import a SQL file

Press `⌘P` and select **Import a SQL file…**. Files from `pg_dump`, `mysqldump`, and `sqlite3 .dump` work. You see the first statements before anything runs.

CAUTION: MySQL and MariaDB cannot undo a `CREATE TABLE`. If a dump fails in the middle, a part of it can stay in the database. Rowbook tells you when this happens.

## Limits

Files must use UTF-8, with a maximum size of 500 MB. Read-only connections refuse imports.
