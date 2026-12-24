# Connect to a database

Paste a URL, or fill in the form. Rowbook opens PostgreSQL, MySQL, MariaDB, and SQLite.

## Use a URL

Copy the URL from your `.env` file or your hosting provider, and paste it in the form:

```
postgres://user:password@db.example.com/shop
mysql://user:password@127.0.0.1:3306/shop
sqlite:///Users/you/shop.db
```

Rowbook fills in the fields. The password goes to the macOS Keychain.

## Choose a database

The database name is optional. Without it, choose a database at the top of the sidebar. To change to another database of the same server, press `⌘K`.

Rowbook opens the same database the next time.

## Connect through SSH

Add `+ssh` to the URL, and put the SSH server first:

```
postgres+ssh://deploy@server.example.com/user:password@127.0.0.1/shop
```

Here, `127.0.0.1` is the address of the database from the SSH server. You can also open **More options**, turn on **Connect through SSH**, and select a server from your `~/.ssh/config`.

Rowbook signs in to SSH with your keys, not with a password. If the server is new, connect to it one time with `ssh` in a terminal. Then accept its key.

## Choose the encryption

Select **Encryption** in **More options**:

| Setting | What it does |
|---|---|
| **If available** | Uses TLS if the server supports it. Does not examine the certificate. |
| **Always** | Always uses TLS. Does not examine the certificate. |
| **Always, verify server** | Always uses TLS. The certificate must be valid for the host. |
| **Never** | Does not use TLS. |

For a database on the internet, use **Always, verify server**. In a PostgreSQL URL, add `?sslmode=verify-full`.

## Protect a connection

**When SQL changes data** in **More options** has three values:

| Setting | What it does |
|---|---|
| **Ask before changes** | Asks before SQL changes data. This is the default. |
| **Read-only** | Refuses all changes. The session on the server is also read-only. |
| **Run immediately** | Does not ask. It still warns about `UPDATE` and `DELETE` without `WHERE`. |

Give each connection a color, for example red for production. The color is next to the name of the connection.
