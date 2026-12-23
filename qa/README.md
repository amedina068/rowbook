# Manual and black-box tests

These scripts start an isolated copy of the app. The copy has its own settings, its own demo database, and no access to your keychain.

| File | Content |
|---|---|
| [FEATURES.md](FEATURES.md) | Each feature, with steps and expected results |
| `up.sh`, `down.sh` | Start and stop one copy |
| `drive.py` | Sends clicks, keys, and text, and makes screenshots |
| `demo.py` | Makes the demo database |

## Start a copy

Install Weston 14 or later. Then build the app with the driver:

```sh
cargo build -p rowbook --features driver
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

## Known limits

- The scripts run only on Linux with Weston. The native menu and the keychain of macOS need a test on a Mac.
- On Linux, `Ctrl` replaces `⌘`.
