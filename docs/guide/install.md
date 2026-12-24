# Install Rowbook

Rowbook needs a Mac with Apple silicon and macOS 12 or later.

## Download the app

1. Download `Rowbook.zip` from the latest [release](https://github.com/amedina068/rowbook/releases).
2. Unzip it, and move **Rowbook** to the Applications folder.
3. Open it. macOS blocks the app the first time, because it does not have an Apple signature yet.
4. Open **System Settings > Privacy & Security**, and select **Open Anyway**.

If there is no release yet, [build the app](#build-from-source) from the source.

## Make sure that the download is correct

Each release has the file `Rowbook.zip.sha256`. Put it in the same folder as `Rowbook.zip`, and run:

```sh
shasum -a 256 -c Rowbook.zip.sha256
```

## Update

1. Quit Rowbook.
2. Replace the app in the Applications folder with the new version.

Your connections and queries stay. macOS can ask again for access to the keychain.

## Build from source

Install Rust from [rustup.rs](https://rustup.rs) and the Xcode command line tools. Then run:

```sh
git clone https://github.com/amedina068/rowbook.git
cd rowbook
scripts/bundle-macos.sh
```

The app is in `dist/Rowbook.app`.

## Remove

Move **Rowbook** to the Trash. Your connections and queries are in `~/Library/Application Support/Rowbook`. The passwords are in the Keychain.
