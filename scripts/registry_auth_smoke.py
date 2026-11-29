"""Exercise same-URL re-login against private NuGet, Docker and Conan fixtures."""
import base64
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
from socketserver import UnixStreamServer
import ssl
import subprocess
import tempfile
from threading import Thread
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from screenshots import ROOT, Terminal


@contextmanager
def private_feed(directory):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=directory, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=Repositor Test CA", "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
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
            if self.path.startswith("/conan/"):
                auth = self.headers.get("Authorization")
                ping = self.path == "/conan/v1/ping"
                login = self.path == "/conan/v2/users/authenticate" and auth == accepted
                check = (self.path == "/conan/v2/users/check_credentials" and
                         auth == "Bearer fixture-conan-session")
                if not (ping or login or check):
                    self.send_error(401)
                    return
                queries.append(self.path)
                payload = b"fixture-conan-session" if login else b"OK"
                self.send_response(200)
                self.send_header("X-Conan-Server-Capabilities", "revisions")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
                return
            if self.headers.get("Authorization") != accepted:
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="fixture"')
                self.send_header("Docker-Distribution-API-Version", "registry/2.0")
                self.end_headers()
                return
            if self.path == "/v2/":
                queries.append(self.path)
                body = {}
            elif self.path == "/v3/index.json":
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
            self.send_header("Docker-Distribution-API-Version", "registry/2.0")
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


def nuget():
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
            [ROOT / "target/debug/repositor", "--list"], env=env, cwd=project, text=True,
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


@contextmanager
def docker_engine(socket, registry, cert):
    # The saved-login Docker command delegates /auth to the engine. Give the CLI
    # an isolated Unix socket that forwards only this operation to our fixture.
    class Engine(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_HEAD(self):
            self.send_response(200)
            self.send_header("API-Version", "1.52")
            self.end_headers()

        def do_POST(self):
            if not self.path.endswith("/auth"):
                self.send_error(404)
                return
            login = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert login["serveraddress"] == registry
            pair = (login["username"] + ":" + login["password"]).encode()
            req = Request(f"https://{registry}/v2/", headers={
                "Authorization": "Basic " + base64.b64encode(pair).decode()})
            try:
                with urlopen(req, context=ssl.create_default_context(cafile=cert), timeout=3):
                    status, response = 200, {"Status": "Login Succeeded"}
            except HTTPError as err:
                status, response = err.code, {"message": "fixture rejected the login"}
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(response).encode())

    with UnixStreamServer(str(socket), Engine) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield
        finally:
            server.shutdown()
            thread.join()


def docker():
    with (tempfile.TemporaryDirectory() as tmp, private_feed(Path(tmp)) as (url, cert, queries),
          docker_engine(Path(tmp) / "engine.sock", url.split("/")[2], cert)):
        home = Path(tmp) / "home"
        config = home / ".docker/config.json"
        config.parent.mkdir(parents=True)
        host = url.split("/")[2]
        expired = base64.b64encode(b"fixture-user:expired").decode()
        config.write_text(json.dumps({"auths": {host: {"auth": expired}}}))
        bins = Path(tmp) / "bin"
        bins.mkdir()
        client = shutil.which("docker")
        if not client:
            raise SystemExit("The Docker CLI is required")
        (bins / "docker").symlink_to(client)
        env = dict(HOME=str(home), PATH=str(bins), XDG_CONFIG_HOME=str(home / ".config"),
                   SSL_CERT_FILE=str(cert), DOCKER_CONFIG=str(config.parent),
                   DOCKER_HOST=f"unix://{tmp}/engine.sock")
        names = [line.split("  (")[0] for line in subprocess.check_output(
            [ROOT / "target/debug/repositor", "--list"], env=env, cwd=home, text=True,
        ).splitlines() if line and not line.startswith(" ")]
        t = Terminal(112, 29, args=(), env=env, cwd=home)
        try:
            t.expect("Package managers")
            t.keys("j" * names.index("Docker") + "l", host)
            t.keys("c", "access restricted (401)")
            t.keys("v\r\r", "Client could not verify")
            assert not queries
            t.keys("L", "Re-login")
            t.keys("fixture-user\treplacement\r", "Docker login saved")
            before = len(queries)
            t.keys("v\r\r", "Docker confirmed login")
            assert len(queries) > before
            t.keys("d", "Log out")
            t.keys("y", "Docker logout completed")
            assert host not in json.loads(config.read_text()).get("auths", {})
        finally:
            t.close()
    print("Docker replaced, verified and removed a saved login with the native client")


def conan():
    with tempfile.TemporaryDirectory() as tmp, private_feed(Path(tmp)) as (url, cert, queries):
        home = Path(tmp) / "home"
        config = home / ".conan2/remotes.json"
        config.parent.mkdir(parents=True)
        endpoint = url.removesuffix("/v3/index.json") + "/conan"
        config.write_text(json.dumps({"remotes": [
            {"name": "lab", "url": endpoint, "verify_ssl": True}]}))
        bins = Path(tmp) / "bin"
        bins.mkdir()
        client = shutil.which("conan")
        if not client:
            raise SystemExit("Conan 2 is required")
        (bins / "conan").symlink_to(client)
        env = dict(HOME=str(home), PATH=str(bins), CONAN_HOME=str(config.parent),
                   XDG_CONFIG_HOME=str(home / ".config"), SSL_CERT_FILE=str(cert),
                   REQUESTS_CA_BUNDLE=str(cert))
        names = [line.split("  (")[0] for line in subprocess.check_output(
            [ROOT / "target/debug/repositor", "--list"], env=env, cwd=home, text=True,
        ).splitlines() if line and not line.startswith(" ")]
        t = Terminal(112, 29, args=(), env=env, cwd=home)
        try:
            t.expect("Package managers")
            t.keys("j" * names.index("Conan") + "l", "lab")
            t.keys("c", "Reachable · HTTP 200")
            t.keys("L", "Re-login")
            t.keys("fixture-user\texpired\r", "Client rejected")
            t.keys("L", "Re-login")
            t.keys("fixture-user\treplacement\r", "Conan confirmed re-login")
            t.keys("v\r\r", "Verified · Conan session")
            assert "/conan/v2/users/check_credentials" in queries
            assert "/conan/v2/users/authenticate" in queries
        finally:
            t.close()
    print("Conan rejected a retired login, created a session and verified it with the native client")


if __name__ == "__main__":
    nuget()
    docker()
    conan()
