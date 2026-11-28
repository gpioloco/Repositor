# Testing ProjectQ

Run `cargo test --locked` for disposable configuration fixtures, credential rotation, preservation of neighboring entries, concurrent-edit checks, relocation, XML escaping, repository toggles and HTTP challenge handling. HTTP tests use synthetic credentials and a loopback service.

## Windows

The Windows build uses native Windows file access control and DPAPI. The GitHub Actions workflow runs formatting, Clippy, tests and a release build on hosted Windows and Ubuntu runners when Actions is available for the repository. It can also be started from the Actions tab.

During initial development the x64 Windows executable was cross-compiled using LLVM-MinGW. The Windows test binary ran under Wine on Linux. This covered native Windows code paths, including ACL writes, NuGet DPAPI encryption, settings moves without symlink privileges, case-insensitive NuGet filenames and Windows configuration discovery. Interactive Windows Terminal behavior and enterprise credential providers still benefit from testing on your Windows installation.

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
