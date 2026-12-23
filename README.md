# rsrdp-client

A Windows-first Remote Desktop client written in Rust with [Rune](https://github.com/anomalyco/rune) for the native UI and [IronRDP](https://github.com/Devolutions/IronRDP) for the protocol.

**Status: v0.1.0 in development.** Linux headless and loopback tests pass. The full Windows build still needs verification. Use test hosts while evaluating the client.

## Run from source

Install [rustup](https://rustup.rs/) and Git. The repository selects Rust 1.99.1 through `rust-toolchain.toml`. The first build downloads the pinned Rune and IronRDP revisions.

- **Windows 10/11:** Install Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. Use the `x86_64-pc-windows-msvc` toolchain.
- **Linux development:** Install a C compiler and linker (`build-essential` on Debian or Ubuntu). Use a graphical desktop for interactive runs. Saving passwords needs a Secret Service keyring (GNOME Keyring or KWallet).

From the repository root:

```sh
cargo run --release --locked -p rsrdp-app
```

Use `--release` for daily use. Debug builds optimize the decoding libraries so they stay usable, but release is faster.

Click **+ → New machine**, enter a name, host (`server` or `server:port`), and username, then save. Select the machine and click **Connect**. Verify any certificate fingerprint with the server administrator before trusting it.

Enter the username as `user`, `DOMAIN\user`, or `user@example.com` (Microsoft accounts). If sign-in fails, the app shows the reason and the server's error text.

### Saved passwords

Turn on **Remember password** in the sign-in dialog. The password is saved after a successful sign-in, and **Connect** then goes straight to the machine. If a connection fails, the next **Connect** shows the dialog again.

To remove it, use **⋯ → Connection settings → Forget saved password**. Deleting the machine, or changing its host or username with **Edit machine**, also removes it.

### In a session

- With the default resolution, the remote desktop opens at the window's size and follows it when you resize. If a server cannot resize in place, the client reconnects once and then keeps that size.
- The desktop opens beside the machine list. Select a connected machine to show its session, or any other machine to connect to it.
- The top bar always lists every open session tab; click one to show it.
- Tabs are remembered. On the next start they all come back, the one you looked at last reconnects (asking for the password if it isn't saved), and the others wait: click a grey tab, then **Connect**.
- A tab stays, disconnected, if its connection drops or fails. **Disconnect** or **Close tab** removes it. The button at its left edge hides or shows the machine list.
- With a session on screen, the top bar also has **Ctrl+Alt+Del**, split view, fullscreen, disconnect, and the **⋯** machine menu. Fullscreen hides the machine list; move the pointer to the top edge to show the bar.
- **Ctrl+Alt+Insert** or **Ctrl+Alt+End** (the `mstsc` shortcut) sends Ctrl+Alt+Del.
- **Ctrl+Alt+Enter** switches between fullscreen and windowed.
- **Ctrl+Alt+Home** leaves fullscreen and returns the keyboard to your computer.
- The window reopens at the size it was last left, maximized if it was.

### Super and other system shortcuts

The remote desktop receives the Super key and other system shortcuts while it has focus **and the mouse pointer is over it**. Move the pointer to the machine list, the toolbar or another window to give them back; no click is needed. Ordinary typing still goes to the remote desktop until you click elsewhere.

On GNOME (Wayland), allow the **Allow inhibiting shortcuts** prompt. **Super+Escape** takes the keyboard back. For GNOME to remember your answer, and to show the app's icon, install the launcher entry after a release build:

```sh
install -Dm644 packaging/rsrdp-client.svg ~/.local/share/icons/hicolor/scalable/apps/rsrdp-client.svg
sed "s#^Exec=.*#Exec=$PWD/target/release/rsrdp-client#" packaging/rsrdp-client.desktop > ~/.local/share/applications/rsrdp-client.desktop
```

If you chose **Deny** and want to be asked again:

```sh
flatpak permission-remove gnome shortcuts-inhibitor rsrdp-client.desktop
```

## Copy and paste

With **Share the clipboard** on, text, formatted text (HTML), images, files and folders copy and paste between this computer and the remote desktop, and between remote desktops, as in `mstsc`.

On Linux:

- GNOME only lets the focused window use the clipboard, so rsrdp reads what you copied when you switch back to it.
- Files copied on the remote computer are downloaded when you paste them, so a large paste takes a while to start. The status bar shows that they are being received. They are kept under `~/.cache/rsrdp-client/clipboard` until rsrdp is closed.

## Explore the UI without a server

```sh
cargo run --locked -p rsrdp-app -- --scene wireframe-default
cargo run --locked -p rsrdp-app -- --scene workspace-split
```

These scenes use sample data and do not connect to remote hosts. Other scenes include `add-machine-modal`, `login`, `connect-failed`, `workspace-connecting`, `empty`, and `active-sessions-popover`.

## Features and limitations

- Organize machines into groups.
- Keep multiple desktop sessions open and display one or two at a time in a resizable split view.
- Choose local OS clipboard integration or direct clipboard sharing between remote sessions. For direct transfers, select direct mode on both connections.
- Remote Desktop shows this computer's drives under `\\tsclient`: your home folder and USB drives on Linux, every drive on Windows. Drives plugged in during a session appear too.
- Configure extra shared folders, read-only or read/write, and mount or unmount them during a session. Newly added paths require a reconnect.
- Full remote desktops only. RemoteApp (single application windows) is not supported.

**Sharing defaults:** Every host you connect to can **read and change** the files in your home folder and on your USB drives (on Windows, on every drive), including files such as SSH keys and shell startup scripts. It also shares a transfer directory as `\\tsclient\transfer`. Before connecting to a host you don't fully trust, turn these off under **⋯ → Connection settings**. Changes apply at the next connection.

## Local data

| Data | Windows location |
| --- | --- |
| Machine profiles and settings | `%APPDATA%\rsrdp-client\config.toml` |
| Saved certificate fingerprints | `%APPDATA%\rsrdp-client\known_hosts.toml` |
| Shared transfer directory | `%LOCALAPPDATA%\rsrdp-client\transfer-bridge\` (Linux: `~/.local/share/rsrdp-client/transfer-bridge/`) |
| Remembered passwords | Windows Credential Manager (Linux: the desktop keyring) |

Linux development builds store profiles and certificate fingerprints in `~/.config/rsrdp-client/`. Passwords are excluded from the TOML configuration. Certificate prompts currently cover certificates that fail normal TLS validation; a valid replacement certificate can bypass the saved fingerprint check.

## Development

```sh
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Capture a headless screenshot and inspect the layout tree:

```sh
cargo run --locked -p rsrdp-app -- --scene wireframe-default --snap hub.png --settle
cargo run --locked -p rsrdp-app -- --scene wireframe-default --tree hub.json --settle
```

The workspace separates domain logic (`rsrdp-core`), OS integration (`rsrdp-platform`), protocol handling (`rsrdp-rdp`), and the Rune UI (`rsrdp-app`). See the [technical specification](specs/20261223T0945-initial.md) for the planned scope and [AGENTS.md](AGENTS.md) for coding and testing rules.
