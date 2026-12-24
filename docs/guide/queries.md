# Write SQL

Press `⌘T` and type. There is no save step: each query is a `.sql` file that Rowbook keeps for you.

## Run

`⌘↵` runs the statement at the cursor. `⌘⇧↵` runs all of them. You can stop a slow query.

Rowbook asks before SQL changes data. For a trusted database, [change this setting](connect.md#protect-production). An `UPDATE` or `DELETE` without `WHERE` always gets a warning.

The result shows the first 10,000 rows. For the rest, [export it](import-export.md#export).

## Name a query

Select the title and type a name. Rowbook writes it as a comment in the first line, so the name stays with the file:

```sql
-- Late orders
select * from orders where status = 'new';
```

Only your user account can read these files, but they are plain text. Do not put passwords in them.

## Find an old query

`⌘Y` opens the history, with the age and the outcome of each query. When you select one, it opens in the editor and does not run.

Statements that set a password stay out of the history. To erase the history, press `⌘P` and select **Clear the query history…**.
