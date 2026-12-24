# Install Rowbook

You need a Mac with Apple silicon and macOS 12 or later.

1. Download `Rowbook.zip` from the [latest release](https://github.com/amedina068/rowbook/releases/latest).
2. Unzip it, and move **Rowbook** to Applications.
3. Open it. macOS blocks the first launch, because the app does not have an Apple signature yet.
4. Open **System Settings > Privacy & Security**, and select **Open Anyway**.

## Verify the download

Each release includes a checksum. Put `Rowbook.zip.sha256` next to the zip, and run:

```sh
shasum -a 256 -c Rowbook.zip.sha256
```

## Update

Quit Rowbook and replace the app in Applications. Your connections and queries stay. macOS can ask again for access to the Keychain.

## Build from source

With [Rust](https://rustup.rs) and the Xcode command line tools:

```sh
git clone https://github.com/amedina068/rowbook.git
cd rowbook
scripts/bundle-macos.sh
```

The result is `dist/Rowbook.app`.

## Uninstall

Move the app to the Trash. To remove your connections and queries too, delete `~/Library/Application Support/Rowbook`. The passwords are in the Keychain.
