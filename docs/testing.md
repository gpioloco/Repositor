# Testing Repositor

Run `cargo test --locked` for disposable configuration fixtures, credential rotation, preservation of neighboring entries, concurrent-edit checks, relocation, XML escaping, repository toggles and HTTP challenge handling. HTTP tests use synthetic credentials and a loopback service.

## Windows

The installer smoke test runs in a disposable Windows user profile. It installs the default and a custom destination containing spaces, compares the installed executable with the release payload, launches the demo inventory, and checks the Start menu shortcut and uninstall registration. It repeats the install and verifies that uninstall preserves the user's settings and an unrelated file in the application directory. The Windows CI job also sets a custom Cargo target directory containing spaces.

The x64 setup executable passed this test under Wine 11.20 from both the default Cargo target directory and a redirected target directory containing spaces.

The installer test runs `rrr --version` and `rrr --list` through a command prompt in an unrelated project. The shell uses the persisted machine and user PATH, and the inventory must include that project's NuGet feed. The test covers a missing user PATH, an existing entry expressed as `%LOCALAPPDATA%`, a PATH longer than 1,024 characters, and a user edit made between install and uninstall.

```powershell
cargo installer
$release = "target\x86_64-pc-windows-msvc\release"
python scripts/windows_installer_smoke.py "$release\repositor_0.1.0_x64-setup.exe" "$release\repositor.exe"
```

The Windows build uses native Windows file access control and DPAPI. The GitHub Actions workflow runs formatting, Clippy, tests and a release build on hosted Windows and Ubuntu runners when Actions is available for the repository. It can also be started from the Actions tab.

The x64 Windows executable was cross-compiled using LLVM-MinGW. All 16 tests passed on Linux and in the Windows test binary under Wine 11.20. They cover Windows ACL writes, NuGet DPAPI encryption, settings moves without symlink privileges, case-insensitive NuGet filenames, folder-feed paths and Windows configuration discovery. The rename regression test opens a pre-rename settings file, follows a relocated file and checks that the new default takes priority when both files exist. Interactive Windows Terminal behavior and enterprise credential providers still need verification on native Windows.

## Linux terminal and native clients

The screenshot script starts the actual Crossterm application on a pseudoterminal. It drives navigation, toggles a NuGet feed, resizes the viewport, saves a masked variable and checks that terminal attributes are restored on exit. It uses the demo home exclusively.

```sh
cargo build --locked
uv run --with pillow --with pyte python scripts/screenshots.py
```

Screenshot rendering uses fontconfig and a monospace font. CaskaydiaMono Nerd Font supplies the brand glyphs in the checked-in images.

The native smoke test uses a temporary home, PATH and project. It edits repositories through the TUI, then reads them using real Conan and NuGet clients. Install Conan 2 and a .NET SDK first.

```sh
uv run --with pillow --with pyte python scripts/native_smoke.py
```

Initial native interoperability checks used Conan 2.34.0 and .NET SDK 8.0.428 on Linux. No production account is required for these tests.

The credential smoke test runs private HTTPS registries on loopback with a temporary CA. It drives NuGet re-login and verification through the TUI with the feed in a project config and the credential in a user config. It checks rejection with a retired token and captures a successful SDK search after replacement. It drives the real Docker CLI through re-login, verification and logout. A disposable Docker Engine API fixture forwards authentication to the local registry. It also checks that Conan rejects a retired login, accepts its replacement and verifies the resulting Conan 2 session. The script requires OpenSSL, the .NET SDK, Docker CLI, Conan 2 and Python 3.10+ on Linux.

```sh
uv run --with pillow --with pyte python scripts/registry_auth_smoke.py
```
