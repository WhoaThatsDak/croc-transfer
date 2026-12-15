# Croc Transfer

A simple desktop app for sending and receiving files with [croc](https://github.com/schollz/croc). There's no terminal involved: pick a file and share the code.

- **Receive**: type the code, choose a folder, and optionally choose a new name for the file. A progress bar shows the download, and every received file gets an "Open in File Explorer" button.
- **Send**: pick one file, or pick a folder and browse it like Explorer (sort by date, name, size or type, with a list view or a covers view that shows video and photo thumbnails). Send the whole folder or just the items you tick.
- **Dashboard**: shows what's moving, what came in and what went out.
- **Sets itself up**: if croc isn't installed, the app downloads it automatically. It checks for app updates at launch, and the **System** page keeps croc up to date.

## Install (Windows)

### Option 1: download it

Download `croc-transfer.exe` from the [latest release](https://github.com/WhoaThatsDak/croc-transfer/releases/latest) and double-click it.

### Option 2: one command

Press **Win + R**, type `cmd`, press **Enter**, then paste this line and press **Enter**:

```bat
mkdir "%LOCALAPPDATA%\CrocTransfer" 2>nul & curl -L -o "%LOCALAPPDATA%\CrocTransfer\croc-transfer.exe" https://github.com/WhoaThatsDak/croc-transfer/releases/latest/download/croc-transfer.exe && start "" "%LOCALAPPDATA%\CrocTransfer\croc-transfer.exe"
```

If you use PowerShell instead, paste this:

```powershell
$d="$env:LOCALAPPDATA\CrocTransfer"; mkdir $d -Force | Out-Null; irm https://github.com/WhoaThatsDak/croc-transfer/releases/latest/download/croc-transfer.exe -OutFile "$d\croc-transfer.exe"; start "$d\croc-transfer.exe"
```

Either command puts the app in `%LOCALAPPDATA%\CrocTransfer` and opens it. You don't need anything else: if croc isn't installed, the app downloads it the first time it starts. To open the app again later, run the same command or double-click `croc-transfer.exe` in that folder.

Windows SmartScreen may warn you the first time because the app isn't code-signed. Click **More info → Run anyway**.

### Check the download (SHA-256)

Each release lists the SHA-256 checksum of `croc-transfer.exe` in its notes and in the `croc-transfer.exe.sha256` file next to the download. To check your copy, run this in Command Prompt from the folder the file is in:

```bat
certutil -hashfile croc-transfer.exe SHA256
```

Or in PowerShell:

```powershell
(Get-FileHash croc-transfer.exe -Algorithm SHA256).Hash
```

The long code it prints must match the one on the release page (upper or lower case doesn't matter). If it doesn't match, delete the file and download it again.

The **Update** button checks this for you: it won't install an app or croc download whose SHA-256 doesn't match the checksum published with it.

On its first launch the app adds **Croc Transfer** to your Start menu, so it shows up under *Recently added* and you can find it by typing "Croc" in Windows search. If you move the exe, the shortcut follows it the next time you open the app.

### Updating

The app checks for updates every time it starts.

- **The app:** the card at the bottom left says **Up to date ✔**, or turns orange with **Update vX** when a new version is out. Click it, then restart when it asks.
- **croc:** open the **System** page. It shows the installed and latest croc versions, and an **Update croc** button when a new one is out. The System entry in the sidebar gets a badge when croc has an update.

## How to use it

1. The sender opens **Send**, picks a file or folder, and gets a code such as `4821-maple-river-comet`.
2. The sender gives that code to the receiver.
3. The receiver opens **Receive**, pastes the code and presses **Receive**. Croc links (`https://getcroc.com/?code=...`) and croc commands (`croc 1234-...`) work too.

## Build it yourself

You need [Rust](https://rustup.rs). Then run:

```bat
git clone https://github.com/WhoaThatsDak/croc-transfer
cd croc-transfer
cargo build --release
```

The app ends up in `target\release\croc-transfer.exe`.

To publish a new version (maintainers only), bump `version` in `Cargo.toml` and run `release.cmd`. It builds the app, writes `croc-transfer.exe.sha256`, and uploads both to a GitHub release. It needs the [GitHub CLI](https://cli.github.com) signed in with `gh auth login`.

## Community

- Discord: https://discord.gg/HJUDk6r2KB
- Support the project: https://ko-fi.com/whoathatsdak

## License

MIT. Croc itself is made by [schollz](https://github.com/schollz/croc) and is MIT-licensed too.
