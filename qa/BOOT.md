# Start a copy

Install Weston 14 or later. Then build the app with the driver:

```sh
cargo build -p tablero --features driver
qa/up.sh one              # Start the copy "one"
qa/down.sh one            # Stop it and delete its data
qa/down.sh --all          # Stop all copies
```

`up.sh` prints one line of JSON:

| Key | Meaning |
|---|---|
| `driver`, `socket` | Run `python3 <driver> <socket>`, and send commands on stdin |
| `sqlite` | The demo database |
| `config` | The settings folder of this copy |
| `log` | The output of the app |

One copy uses about 300 MB of memory. `drive.py` starts with a list of its commands.
