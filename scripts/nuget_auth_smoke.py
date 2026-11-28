"""Exercise same-URL re-login against a private, disposable NuGet V3 feed."""
import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import ssl
import subprocess
import tempfile
from threading import Thread

from screenshots import ROOT, Terminal


@contextmanager
def private_feed(directory):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=directory, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=ProjectQ Test CA", "-addext", "basicConstraints=critical,CA:TRUE",
            "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
            "-keyout", "server.key", "-out", "server.csr")
    (directory / "extensions").write_text("subjectAltName=DNS:localhost,IP:127.0.0.1\n"
                                        "basicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-days", "1", "-in", "server.csr", "-CA", "ca.pem",
            "-CAkey", "ca.key", "-CAcreateserial", "-extfile", "extensions", "-out", "server.pem")
    accepted = "Basic " + base64.b64encode(b"fixture-user:replacement").decode()
    queries = []

    class Feed(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            if self.headers.get("Authorization") != accepted:
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="fixture"')
                self.end_headers()
                return
            if self.path == "/v3/index.json":
                body = {"version": "3.0.0", "resources": [
                    {"@id": base + "/query", "@type": kind} for kind in
                    ("SearchQueryService", "SearchQueryService/3.0.0-beta",
                     "SearchQueryService/3.0.0-rc", "SearchQueryService/3.5.0")]}
            elif self.path.startswith("/query?"):
                queries.append(self.path)
                body = {"totalHits": 0, "data": []}
            else:
                self.send_error(404)
                return
            payload = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    with ThreadingHTTPServer(("127.0.0.1", 0), Feed) as server:
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(directory / "server.pem", directory / "server.key")
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        base = f"https://127.0.0.1:{server.server_port}"
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield base + "/v3/index.json", directory / "ca.pem", queries
        finally:
            server.shutdown()
            thread.join()


def main():
    with tempfile.TemporaryDirectory() as tmp, private_feed(Path(tmp)) as (url, cert, queries):
        home = Path(tmp) / "home"
        project = home / "work"
        project.mkdir(parents=True)
        (project / "NuGet.Config").write_text(
            f'<configuration><packageSources><clear/><add key="Lab" value="{url}"/>'
            '</packageSources></configuration>'
        )
        # Credentials written in the user config must resolve for the project feed.
        user = home / ".nuget/NuGet/NuGet.Config"
        user.parent.mkdir(parents=True)
        user.write_text("<configuration/>")
        bins = Path(tmp) / "bin"
        bins.mkdir()
        sdk = shutil.which("dotnet")
        if not sdk:
            raise SystemExit("A .NET SDK is required")
        (bins / "dotnet").symlink_to(sdk)
        env = dict(HOME=str(home), PATH=str(bins), XDG_CONFIG_HOME=str(home / ".config"),
                   SSL_CERT_FILE=str(cert), DOTNET_CLI_HOME=str(home),
                   DOTNET_NOLOGO="1", DOTNET_CLI_TELEMETRY_OPTOUT="1")
        names = [line.split("  (")[0] for line in subprocess.check_output(
            [ROOT / "target/debug/projectq", "--list"], env=env, cwd=project, text=True,
        ).splitlines() if line and not line.startswith(" ")]
        t = Terminal(112, 29, args=(), env=env, cwd=project)
        try:
            t.expect("Package managers")
            t.keys("j" * names.index("NuGet") + "l", "Lab")
            t.keys("c", "access restricted (401)")
            t.keys("L", "Re-login")
            t.keys("fixture-user\texpired\r", "Replacement credential saved")
            t.keys("v\r\r", "Checking")
            # SDK retry behavior varies when credentials are rejected. The UI must
            # never claim that the retired login was verified.
            t.expect("could not", timeout=18)
            assert not queries
            t.keys("L", "Re-login")
            t.keys("fixture-user\treplacement\r", "Replacement credential saved")
            t.keys("v\r\r", "Checking")
            t.expect("Verified · NuGet could read", timeout=18)
            assert queries
            assert url in (project / "NuGet.Config").read_text()
            assert "replacement" in user.read_text()
        finally:
            t.close()
    print("NuGet rejected a retired token and accepted a replacement for the same feed")


if __name__ == "__main__":
    main()
