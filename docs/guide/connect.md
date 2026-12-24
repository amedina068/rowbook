# Connect to a database

Paste the URL from your `.env` file, and Rowbook fills in the form:

```
postgres://user:password@db.example.com/shop
mysql://user:password@127.0.0.1:3306/shop
sqlite:///Users/you/shop.db
```

The password goes to the Keychain, not to a file.

## Leave out the database name

If the URL has no database, choose one at the top of the sidebar. `⌘K` switches to another database on the same server. Rowbook remembers the last one.

## SSH

Add `+ssh`, and put the SSH server first:

```
postgres+ssh://deploy@server.example.com/user:password@127.0.0.1/shop
```

The second address is the one that the SSH server sees, so `127.0.0.1` is the server itself. To choose a host from `~/.ssh/config`, use **More options > Connect through SSH**.

Rowbook signs in with your SSH keys. It does not support SSH passwords. If you have never connected to the server, run `ssh` one time in a terminal to accept its host key.

## Encryption

For a database on the internet, use **Always, verify server**. The PostgreSQL equivalent is `?sslmode=verify-full`.

| **More options > Encryption** | TLS | Verifies the certificate |
|---|---|---|
| **If available** | If the server supports it | No |
| **Always** | Yes | No |
| **Always, verify server** | Yes | Yes |
| **Never** | No | No |

## Protect production

Set **More options > When SQL changes data** for each connection:

| Setting | Effect |
|---|---|
| **Ask before changes** | Asks before SQL changes data. This is the default. |
| **Read-only** | Refuses changes, and opens a read-only session on the server. |
| **Run immediately** | Asks only about `UPDATE` and `DELETE` without `WHERE`. |

Then give production a color, such as red. It stays next to the connection name.
