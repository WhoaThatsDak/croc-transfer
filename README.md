# Croc Transfer

A simple desktop app for sending and receiving files with [croc](https://github.com/schollz/croc). There's no terminal involved: pick a file and share the code.

- **Receive**: type the code, choose a folder, and optionally choose a new name for the file. A progress bar shows the download, and every received file gets an "Open in File Explorer" button.
- **Send**: pick one file, or pick a folder and browse it like Explorer (sort by date, name, size or type, with a list view or a covers view that shows video and photo thumbnails). Send the whole folder or just the items you tick.
- **Dashboard**: shows what's moving, what came in and what went out.
- **Sets itself up**: if croc isn't installed, the app downloads it automatically. The **Update** button gets the newest version of the app and of croc.

## Download (Windows)

**Easiest:** download `croc-transfer.exe` from the [latest release](https://github.com/WhoaThatsDak/croc-transfer/releases/latest) and double-click it.

**One command:** open Command Prompt and paste this. It downloads the app to your Downloads folder and starts it:

```bat
curl -L -o "%USERPROFILE%\Downloads\croc-transfer.exe" https://github.com/WhoaThatsDak/croc-transfer/releases/latest/download/croc-transfer.exe && start "" "%USERPROFILE%\Downloads\croc-transfer.exe"
```

Windows SmartScreen may warn you the first time because the app isn't code-signed. Click **More info → Run anyway**.

## How to use it

1. The sender opens **Send**, picks a file or folder, and gets a code such as `4821-maple-river-comet`.
2. The sender gives that code to the receiver.
3. The receiver opens **Receive**, pastes the code and presses **Receive**.

## Build it yourself

You need [Rust](https://rustup.rs). Then run:

```bat
git clone https://github.com/WhoaThatsDak/croc-transfer
cd croc-transfer
cargo build --release
```

The app ends up in `target\release\croc-transfer.exe`.

## Community

- Discord: https://discord.gg/HJUDk6r2KB
- Support the project: https://ko-fi.com/whoathatsdak

## License

MIT. Croc itself is made by [schollz](https://github.com/schollz/croc) and is MIT-licensed too.
