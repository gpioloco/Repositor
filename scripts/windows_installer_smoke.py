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


def user_path():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as key:
            return winreg.QueryValueEx(key, "Path")
    except FileNotFoundError:
        return None


def set_user_path(value):
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, "Environment") as key:
        if value is not None:
            text, kind = value
            winreg.SetValueEx(key, "Path", 0, kind, text)
        elif user_path() is not None:
            winreg.DeleteValue(key, "Path")


def from_shell(project, command):
    # The test process predates Setup. Rebuild its child's PATH from the same
    # persisted machine and user values a newly opened terminal receives.
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,
                        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment") as key:
        system, _ = winreg.QueryValueEx(key, "Path")
    raw, kind = user_path()
    path = winreg.ExpandEnvironmentStrings(raw) if kind == winreg.REG_EXPAND_SZ else raw
    env = dict(os.environ, PATH=winreg.ExpandEnvironmentStrings(system) + ";" + path)
    return subprocess.check_output([os.environ["COMSPEC"], "/d", "/c", command],
                                   cwd=project, env=env, timeout=45).decode("utf-8")


def install(setup, destination=None):
    command = subprocess.list2cmdline([str(setup), "/S"])
    if destination:
        # NSIS requires /D= last, with the path unquoted even when it has spaces.
        command += " /D=" + str(destination)
    subprocess.run(command, check=True, timeout=90)


def verify(directory, expected_hash, shortcut_hash, start_menu, project):
    exe = directory / "repositor.exe"
    assert hashlib.sha256(exe.read_bytes()).digest() == expected_hash, exe
    assert hashlib.sha256((directory / "rrr.exe").read_bytes()).digest() == shortcut_hash
    assert from_shell(project, "rrr --version").startswith("repositor ")
    assert "rrr-project-feed" in from_shell(project, "rrr --list")
    assert Path(registry(UNINSTALL, "InstallLocation").strip('"')) == directory
    assert Path(registry(UNINSTALL, "UninstallString").strip('"')) == directory / "uninstall.exe"
    assert any(start_menu.rglob("Repositor.lnk")), "Start menu shortcut missing"
    assert subprocess.check_output([exe, "--version"], text=True, timeout=20).startswith("repositor ")
    assert "NuGet" in subprocess.check_output([exe, "--demo", "--list"], timeout=30).decode("utf-8")


def uninstall(directory, expected_path):
    subprocess.run([directory / "uninstall.exe", "/S"], check=True, timeout=90)
    deadline = time.monotonic() + 45
    # The uninstaller can relaunch itself from TEMP to delete its original file.
    while time.monotonic() < deadline:
        if (not (directory / "repositor.exe").exists()
                and not (directory / "uninstall.exe").exists()
                and not (directory / "rrr.exe").exists() and user_path() == expected_path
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
    shortcut_hash = hashlib.sha256(args.payload.with_name("rrr.exe").read_bytes()).digest()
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
        project = Path(tmp) / "Another project"
        project.mkdir()
        (project / "NuGet.Config").write_text(
            '<configuration><packageSources><add key="rrr-project-feed" '
            'value="https://example.invalid/v3/index.json"/></packageSources></configuration>')
        long_path = ";".join(r"%USERPROFILE%\Development tools" + str(i) for i in range(80))
        existing = r"%LOCALAPPDATA%\Repositor"
        scenarios = [
            (default, None, (str(default), winreg.REG_EXPAND_SZ)),
            (custom, (long_path, winreg.REG_EXPAND_SZ), (long_path + ";" + str(custom), winreg.REG_EXPAND_SZ)),
            (default, (existing, winreg.REG_EXPAND_SZ), (existing, winreg.REG_EXPAND_SZ)),
            (custom, (r"C:\Other tools", winreg.REG_SZ), (r"C:\Other tools;" + str(custom), winreg.REG_SZ)),
        ]
        saved_path = user_path()
        try:
            for index, (directory, before, installed) in enumerate(scenarios):
                set_user_path(before)
                install(setup, directory if index else None)
                assert user_path() == installed, "Incorrect user PATH after install"
                verify(directory, expected, shortcut_hash, menu, project)
                install(setup)
                assert user_path() == installed, "Duplicate PATH entry after reinstall"
                verify(directory, expected, shortcut_hash, menu, project)
                if index == 0:
                    blocked = Path(tmp) / "Blocked install"
                    (blocked / "repositor.exe").mkdir(parents=True)
                    try:
                        install(setup, blocked)
                    except subprocess.CalledProcessError:
                        pass
                    else:
                        raise AssertionError("Setup accepted a directory in place of its executable")
                    assert user_path() == installed, "Failed installation changed the working PATH"
                    assert from_shell(project, "rrr --version").startswith("repositor ")
                if directory == custom:
                    # Simulate a user editing their PATH after installation.
                    extra = r";C:\Added later"
                    set_user_path((installed[0] + extra, installed[1]))
                    before = (before[0] + extra, before[1])
                marker = directory / "unrelated.txt"
                marker.write_text("keep")
                uninstall(directory, before)
                assert marker.read_text() == "keep"
                assert settings.read_bytes() == sample
                assert not any(menu.rglob("Repositor.lnk"))
                marker.unlink()
                directory.rmdir()
                print(f"Verified rrr from another project, repair and PATH cleanup in {directory}", flush=True)
        finally:
            set_user_path(saved_path)
    settings.unlink()
    settings.parent.rmdir()
    # NSIS remembers the last selected directory, even after uninstall.
    if registry(LOCATION, "") == str(custom):
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, LOCATION, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as handle:
            winreg.DeleteValue(handle, "")


if __name__ == "__main__":
    main()
