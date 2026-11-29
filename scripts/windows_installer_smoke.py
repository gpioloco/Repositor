"""Check a built installer in a disposable Windows user profile."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import time
import winreg


UNINSTALL = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Repositor"
LOCATION = r"Software\Repositor\Repositor"


def registry(key, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0,
                            winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as handle:
            return winreg.QueryValueEx(handle, name)[0]
    except FileNotFoundError:
        return None


def install(setup, destination=None):
    command = subprocess.list2cmdline([str(setup), "/S"])
    if destination:
        # NSIS requires /D= last, with the path unquoted even when it has spaces.
        command += " /D=" + str(destination)
    subprocess.run(command, check=True, timeout=90)


def verify(directory, expected_hash, start_menu):
    exe = directory / "repositor.exe"
    assert hashlib.sha256(exe.read_bytes()).digest() == expected_hash, exe
    assert Path(registry(UNINSTALL, "InstallLocation").strip('"')) == directory
    assert Path(registry(UNINSTALL, "UninstallString").strip('"')) == directory / "uninstall.exe"
    assert any(start_menu.rglob("Repositor.lnk")), "Start menu shortcut missing"
    assert subprocess.check_output([exe, "--version"], text=True, timeout=20).startswith("repositor ")
    assert "NuGet" in subprocess.check_output([exe, "--demo", "--list"], timeout=30).decode("utf-8")


def uninstall(directory):
    subprocess.run([directory / "uninstall.exe", "/S"], check=True, timeout=90)
    deadline = time.monotonic() + 45
    # The uninstaller can relaunch itself from TEMP to delete its original file.
    while time.monotonic() < deadline:
        if (not (directory / "repositor.exe").exists()
                and not (directory / "uninstall.exe").exists()
                and registry(UNINSTALL, "DisplayName") is None):
            return
        time.sleep(0.2)
    raise AssertionError(f"Uninstall did not finish for {directory}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("setup", type=Path)
    parser.add_argument("payload", type=Path)
    args = parser.parse_args()
    setup = args.setup.resolve(strict=True)
    expected = hashlib.sha256(args.payload.read_bytes()).digest()
    default = Path(os.environ["LOCALAPPDATA"]) / "Repositor"
    roaming = Path(os.environ["APPDATA"])
    settings = roaming / "repositor" / "settings.toml"
    menu = roaming / "Microsoft/Windows/Start Menu/Programs"
    if (default.exists() or settings.parent.exists() or any(menu.rglob("Repositor.lnk"))
            or registry(UNINSTALL, "DisplayName") or registry(LOCATION, "")):
        raise SystemExit("Use a disposable Windows user profile without an existing Repositor installation.")
    settings.parent.mkdir()
    sample = b"# installer test\n"
    settings.write_bytes(sample)
    with tempfile.TemporaryDirectory(prefix="Repositor setup ") as tmp:
        custom = Path(tmp) / "Custom app directory"
        for directory in (default, custom):
            install(setup, custom if directory == custom else None)
            verify(directory, expected, menu)
            install(setup)
            verify(directory, expected, menu)
            marker = directory / "unrelated.txt"
            marker.write_text("keep")
            uninstall(directory)
            assert marker.read_text() == "keep"
            assert settings.read_bytes() == sample
            assert not any(menu.rglob("Repositor.lnk"))
            marker.unlink()
            directory.rmdir()
            print(f"Verified install, reinstall and uninstall in {directory}", flush=True)
    settings.unlink()
    settings.parent.rmdir()
    # NSIS remembers the last selected directory, even after uninstall.
    if registry(LOCATION, "") == str(custom):
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, LOCATION, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as handle:
            winreg.DeleteValue(handle, "")


if __name__ == "__main__":
    main()
