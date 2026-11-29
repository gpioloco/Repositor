"""Render screenshots from a real PTY running repositor --demo (Pillow and pyte)."""
import codecs
import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import termios
import time

from PIL import Image, ImageDraw, ImageFont
import pyte

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "docs" / "screenshots"


class Terminal:
    def __init__(self, cols, rows, *, args=("--demo",), env=None, cwd=ROOT):
        self.master, slave = pty.openpty()
        self.slave = slave
        self.before = termios.tcgetattr(slave)
        self.screen = pyte.Screen(cols, rows)
        self.resize(cols, rows)
        self.stream = pyte.Stream(self.screen)
        self.decoder = codecs.getincrementaldecoder("utf-8")()
        env = dict(os.environ if env is None else env, TERM="xterm-256color")
        env.pop("NO_COLOR", None)
        self.proc = subprocess.Popen(
            [ROOT / "target/debug/repositor", *args], cwd=cwd, env=env,
            stdin=slave, stdout=slave, stderr=slave,
        )

    def resize(self, cols, rows):
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self.screen.resize(rows, cols)

    def expect(self, text, timeout=5):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if select.select([self.master], [], [], 0.05)[0]:
                self.stream.feed(self.decoder.decode(os.read(self.master, 65536)))
                continue
            if text in "\n".join(self.screen.display):
                return
        raise AssertionError(f"Missing {text!r}\n" + "\n".join(self.screen.display))

    def keys(self, keys, expect):
        os.write(self.master, keys.encode())
        self.expect(expect)

    def save(self, name):
        cols, rows = self.screen.columns, self.screen.lines
        size = 17
        colors = {"default": "#12191b", "white": "#e5eae5", "black": "#12191b"}
        def color(val):
            return colors.get(val, "#" + val)
        def font(style):
            path = subprocess.check_output(
                ["fc-match", "-f", "%{file}", f"CaskaydiaMono Nerd Font:style={style}"], text=True
            )
            return ImageFont.truetype(path, size)
        regular, bold = font("Regular"), font("Bold")
        cw, ch = round(regular.getlength("M")), 23
        pic = Image.new("RGB", (cols * cw, rows * ch), colors["default"])
        draw = ImageDraw.Draw(pic)
        for y in range(rows):
            for x in range(cols):
                cell = self.screen.buffer[y][x]
                pos = x*cw, y*ch
                draw.rectangle((*pos, pos[0]+cw-1, pos[1]+ch-1), fill=color(cell.bg))
        for y in range(rows):
            for x in range(cols):
                cell = self.screen.buffer[y][x]
                pos = x*cw, y*ch
                if cell.data == "│":
                    draw.line((pos[0]+cw//2, pos[1], pos[0]+cw//2, pos[1]+ch), fill=color(cell.fg))
                elif cell.data.strip():
                    draw.text((pos[0], pos[1]+1), cell.data, font=bold if cell.bold else regular,
                              fill=color(cell.fg))
        OUTPUT.mkdir(parents=True, exist_ok=True)
        pic.save(OUTPUT / (name + ".png"), optimize=True)

    def close(self):
        try:
            os.write(self.master, b"\x03")
            assert self.proc.wait(timeout=3) == 0
            assert self.before == termios.tcgetattr(self.slave), "Terminal attributes changed"
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
            os.close(self.master)
            os.close(self.slave)


def main():
    t = Terminal(96, 25)
    try:
        t.expect("Package managers")
        assert "Repositor" in t.screen.display[1]
        t.keys("j", "center2.conan.io")
        t.save("inventory")
        t.keys("l", "Reachability")
        t.keys("j", "/conan/stable")
        t.save("conan")
        t.keys("hjjjjjl", "Engineering")
        assert "NuGet" in t.screen.display[1]
        t.keys("x", "configuration saved")
        assert "Disabled" in "\n".join(t.screen.display)
        t.keys("x", "Enabled")
        t.resize(48, 18)
        t.keys("j", "Nightly")
        t.save("nuget-narrow")
        t.resize(96, 25)
        t.keys("sa", "Add stored value")
        t.keys("BUILD_TOKEN\tfixture-only\r", "Stored value saved")
        assert "fixture-only" not in "\n".join(t.screen.display)
        t.save("settings")
    finally:
        t.close()


if __name__ == "__main__":
    main()
