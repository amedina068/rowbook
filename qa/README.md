# Manual and black-box tests

These scripts start an isolated copy of the app. The copy has its own settings, its own demo database, and no access to your keychain.

| File | Content |
|---|---|
| [FEATURES.md](FEATURES.md) | Each feature, with steps and expected results |
| [BOOT.md](BOOT.md) | How to start, control, and stop a copy |
| `up.sh`, `down.sh` | Start and stop one copy |
| `drive.py` | Sends clicks, keys, and text, and makes screenshots |
| `demo.py` | Makes the demo database |

Known limits:

- The scripts run only on Linux with Weston. The native menu and the keychain of macOS need a test on a Mac.
- On Linux, `Ctrl` replaces `⌘`.
