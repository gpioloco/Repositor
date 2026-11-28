# ProjectQ

Inspect package registries, check access, and replace expired credentials from one Rust TUI. ProjectQ detects installed clients and recognized configuration files when it opens. It supports Windows and Linux.

![Package manager inventory with Conan selected and three configured repositories](docs/screenshots/inventory.png)

## Run

With a packaged build, extract the archive and open a terminal in the extracted directory. Run `.\projectq.exe` on Windows or `./projectq` on Linux. Add `--demo` to try repository edits and the settings panel with disposable data.

From a checkout, use a Rust 1.91 or newer toolchain.

```sh
cargo install --path . --locked
projectq
```

Open it from your project directory to include project-level configuration. On Windows, run `projectq.exe` in Windows Terminal or PowerShell. For a local build, use `cargo run --locked`. Brand icons use a Nerd Font. Choose **Settings → Icon style** for plain marks.

```sh
projectq --demo
projectq --list
projectq --config "C:\Tools\ProjectQ\settings.toml"
```

The demo uses temporary files and keeps network checks offline. Edits disappear when you quit. `--list` prints the inventory for use in a regular console. Piped output uses that format automatically.

## Use a registry

1. Select a manager with **↑/↓** or **k/j**. Press **Enter**, **→** or **l** to see its repositories.
2. Press **c** to check the selected endpoint. An HTTP 401 can confirm that a private registry is reachable.
3. Press **v** to verify access. Choose the client’s saved login where available, or use a one-time credential or a key from Settings. The form shows the destination before you submit.
4. Press **L** (uppercase) to re-login to the same endpoint with a replacement token and, where applicable, a username. Use **v** again to check the result.
5. Use **a** to add, **e** to edit, **d** to remove, and **x** to enable or disable a source where supported. The footer shows the available actions and supports mouse clicks.
6. Read **Quick reference** below the list, or press **w** for the complete commands and config paths. **Enter** opens scrollable details. **h** or **Esc** goes back.

![Conan repository screen with reachability, credential state and native command reference](docs/screenshots/conan.png)

For example, open **NuGet**, select an engineering feed and press **L**. Enter the new username and token. ProjectQ preserves the source URL and package mappings. On Windows it writes a NuGet-compatible, current-user DPAPI password. On Linux the form identifies the private plaintext credential file. **v → NuGet feed read** checks a protected feed through the .NET SDK.

On a narrow terminal, the wiki stays below the list. Press **Enter** for the selected endpoint and its check results. [NuGet at 48 columns](docs/screenshots/nuget-narrow.png)

For **Docker**, use **a → Registry login** to add a host, **L** to rotate its login and **d** to log out. ProjectQ passes the token to Docker through standard input. Daemon mirrors have their own add/edit/remove operations. Apply mirror changes to the relevant Docker daemon before testing pulls.

## Settings

Press **s** to open Settings. **a** adds a key and value, **e** edits the selection, and **d** removes a key. Values are masked. Verification forms let you select a stored key. In re-login forms, enter `@BUILD_TOKEN` to use a key named `BUILD_TOKEN`.

| Platform | Default ProjectQ settings |
|---|---|
| Windows | `%APPDATA%\projectq\settings.toml` |
| Linux | `$XDG_CONFIG_HOME/projectq/settings.toml`, falling back to `~/.config/projectq/settings.toml` |

Settings and optional values share one TOML file. Stored values are **plaintext**. New writes use mode `0600` on Linux or a protected Windows ACL granting access to the current account and SYSTEM. Package managers continue to own their native logins. Startup reads registry definitions and leaves the optional store empty until you add a value.

Select **Config file** and enter an absolute path to move the file. An alias at its old location keeps future launches working. Linux uses a symlink and Windows uses a location-only pointer. `--config` and `PROJECTQ_CONFIG` also select a file.

![Settings panel with the config location and a masked variable](docs/screenshots/settings.png)

## Supported clients

| Ecosystem | Clients |
|---|---|
| Windows packages | WinGet, Chocolatey, Scoop |
| Rust and C/C++ | Cargo, Conan 2, vcpkg |
| Python | pip, uv, Poetry, Twine, Conda (also detects mamba and micromamba) |
| JavaScript | npm, pnpm, Yarn, Bun |
| Containers and Kubernetes | Docker, Helm |
| .NET, Go and JVM | NuGet, Go modules, Maven, Gradle |
| PHP and Ruby | Composer, RubyGems |
| System packages | APT, DNF/YUM, pacman, Homebrew, Flatpak |

The [manager guide](docs/manager-guide.md) covers all 28 clients, supported operations and upstream references. For executable build scripts and other complex definitions, **E** opens the native source file in `VISUAL` or `EDITOR` and rescans when it closes. The defaults are Notepad on Windows and vi on Linux.

## How to read a check

| Result | Meaning |
|---|---|
| Reachable | The endpoint answered. Its HTTP status and response time appear separately from credential status. |
| Verified | A native identity check succeeded, Docker confirmed login, or a protected endpoint accepted the supplied credential. This describes the operation tested. |
| Public read | The same resource answered anonymously. The check cannot establish token validity. |
| Rejected / denied | A 401 rejects the credential. A 403 can also indicate insufficient scope. |
| Inconclusive | The server redirected, lacked the expected identity API, or the client could not establish authenticated access. |

ProjectQ’s direct credential requests require HTTPS and keep redirects disabled. It does not publish packages to test upload-only credentials. Full-length results remain available in repository details. Check results last for the session and clear on rescan.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The GitHub Actions workflow builds Windows and Linux release artifacts on a pull request or manual run. The [testing notes](docs/testing.md) describe platform coverage, terminal screenshots and optional native-client checks.

The TUI uses Ratatui with Crossterm. Its layout draws on Damir Sokolovsky’s Unslop design guidance (CC BY 4.0) and the Terminal UI Engineering and Design skill. [Ratatui](https://ratatui.rs/) · [Unslop](https://github.com/heydamir/unslop) · [TUI design skill](https://github.com/tachyon-beep/skillpacks/tree/main/plugins/lyra-tui-designer/skills/using-tui-designer)
