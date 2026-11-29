"""Check Repositor writes with actual Conan 2 and NuGet CLIs in a disposable home."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from screenshots import ROOT, Terminal


def main():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp) / "home"
        project = home / "build"
        project.mkdir(parents=True)
        bins = Path(tmp) / "bin"
        bins.mkdir()
        for name in ("dotnet", "conan"):
            exe = shutil.which(name)
            if exe is None:
                raise SystemExit(f"{name} is required")
            (bins / name).symlink_to(exe)
        env = dict(
            HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"), PATH=str(bins),
            DOTNET_CLI_HOME=str(home), DOTNET_NOLOGO="1", DOTNET_CLI_TELEMETRY_OPTOUT="1",
            CONAN_HOME=str(home / ".conan2"), TERM="xterm-256color",
        )
        def cli(*args):
            return subprocess.check_output(args, env=env, cwd=project, text=True)
        xml = home / ".nuget/NuGet/NuGet.Config"
        xml.parent.mkdir(parents=True)
        xml.write_text('<configuration><packageSources><add key="LabFeed" '
                       'value="https://feed.example.org/index.json" /></packageSources></configuration>')
        cli("conan", "remote", "list", "-f", "json")
        names = [line.split("  (")[0] for line in cli(ROOT / "target/debug/repositor", "--list").splitlines()
                 if line and not line.startswith(" ")]
        t = Terminal(100, 26, args=(), env=env, cwd=project)
        try:
            t.expect("Package managers")
            t.keys("j" * names.index("Conan") + "l", "conancenter")
            t.keys("a", "Repository name")
            t.keys("local-ci\thttps://conan.example.org/api\r", "Repository added")
            t.keys("x", "configuration saved")
            remotes = json.loads(cli("conan", "remote", "list", "-f", "json"))
            assert any(r["name"] == "local-ci" and not r["enabled"] for r in remotes)
            t.keys("x", "Enabled")
            t.keys("d", "Remove repository?")
            t.keys("y", "configuration saved")
            assert "local-ci" not in cli("conan", "remote", "list", "-f", "json")
            t.keys("h" + "j" * (names.index("NuGet") - names.index("Conan")) + "l", "LabFeed")
            t.keys("x", "configuration saved")
            assert "LabFeed [Disabled]" in cli("dotnet", "nuget", "list", "source", "--configfile", xml)
            t.keys("x", "Enabled")
            t.keys("a", "Repository name")
            t.keys("LocalFeed\thttps://nuget.example.org/v3/index.json\r", "Repository added")
            assert "LocalFeed [Enabled]" in cli("dotnet", "nuget", "list", "source", "--configfile", xml)
        finally:
            t.close()
        print("Native Conan and NuGet clients recognized the TUI changes")


if __name__ == "__main__":
    main()
