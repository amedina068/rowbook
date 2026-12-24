# Write SQL

Press `⌘T` for a new query. Queries save themselves.

## Run a query

- `⌘↵` runs the statement at the cursor.
- `⌘⇧↵` runs all the statements.

While you type, Rowbook suggests tables, aliases, and columns. If a query is slow, you can stop it.

By default, Rowbook asks before SQL changes data. It always warns about `UPDATE` and `DELETE` without `WHERE`.

A result shows a maximum of 10,000 rows. To get all of them, [export the result](import-export.md#export).

## Name a query

Select the title at the top, type a name, and press `↵`. The name is a comment in the first line:

```sql
-- Late orders
select * from orders where status = 'new';
```

Each query is a plain `.sql` file that only your user account can read. Do not write passwords in a query.

## Find an old query

Press `⌘Y`. The history shows each query that you ran, with its age and its result. If you select one, Rowbook opens it, but it does not run it.

The history does not keep a statement that sets a password. To remove the history, press `⌘P` and select **Clear the query history…**.
