# Read and change tables

Select a table in the sidebar to see its rows. More rows load when you scroll.

## Find a row

- To search in all columns, press `⌘F`, type a word, and press `↵`.
- To filter one column, select the column and an operator. You can add more filters.
- To keep only the rows with the same value, right-click a cell and select **Show only this value**.
- To sort, select the header of a column.
- To remove the filters, press `esc` in a filter.

The server does the filters and the sorting, so they use the full table.

## Change data

1. Press `↵` on a cell, type the value, and press `↵` again. The cell gets a color.
2. Press `⌘I` to add a row, or `⌫` to delete the selected rows.
3. Press `⌘S`. Rowbook shows the SQL.
4. Read the SQL, and select **Save**.

Your changes stay on your computer until step 4. To undo a change, press `⌘Z`. If you open another table, the changes wait, and a dot marks the table.

One transaction saves all the changes. Each changed row must match exactly one row in the database. If it does not, Rowbook cancels the full transaction.

A table without a primary key is read-only.

## Read a long value

Press `Space` on a cell. A panel shows the full text or the JSON. In this panel, `↵` keeps the text and `⇧↵` adds a line.

## Go to a related row

A column with an arrow in its header is a foreign key. Select a cell in this column, and press `⌘↵`. The row that it names opens. To go back, press `⌘[`.

## See the structure

Press `⌘D`. Rowbook shows the columns, the types, the indexes, and the foreign keys. Press `esc` to see the rows again.

## Copy rows

Press `⇧↓` or `⇧↑` to select more rows, and `⌘C` to copy them. Right-click for CSV, JSON, and `INSERT`.
