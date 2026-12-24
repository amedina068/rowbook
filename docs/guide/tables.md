# Read and change tables

Edit a table like a spreadsheet. Nothing reaches the database until you read the SQL and save.

## Find a row

Press `⌘F`, type a word, and press `↵` to search every column. You can also filter by one column, or combine filters.

Right-click a cell and select **Show only this value** to get the rows that match it. Select a column header to sort. Press `esc` in a filter to clear all of them.

Filters and sorting run on the server, so they cover the full table and not only the rows on screen.

## Change data

1. Press `↵` on a cell, type, and press `↵` again. `⌘I` adds a row, and `⌫` deletes the selected rows.
2. Press `⌘S` and read the SQL.
3. Select **Save**.

You can open other tables before you save. A dot marks each table with changes. `⌘Z` undoes a change that is not saved.

One transaction saves everything. If a changed row does not match exactly one row in the database, Rowbook cancels the transaction.

### If somebody else changed the row

Before it saves, Rowbook reads the changed cells again. If a value is different from the one that you saw, nothing is saved. You see the current value next to yours:

- **Keep editing** saves nothing. The table now has the current values below your changes, so an undo shows them.
- **Overwrite** saves your values.

If you delete a row, Rowbook compares all its values.

A table without a primary key is read-only, because Rowbook cannot identify its rows.

## Read long text and JSON

Press `Space` to open the full value in a panel. If you edit it there, `⇧↵` adds a line and `↵` keeps the text.

## Follow a foreign key

An arrow in the header marks a foreign key. Press `⌘↵` on a cell to open the related row, and `⌘[` to go back.

## See the structure

`⌘D` switches between the rows and the columns, types, indexes, and foreign keys.

## Copy rows

Select rows with `⇧↓` or `⇧↑`, then press `⌘C`. Right-click to copy them as CSV, JSON, or `INSERT`.
