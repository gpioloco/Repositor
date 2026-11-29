use crate::{
    catalog::{Context, Kind},
    edit::simple_name,
    inventory::{Remote, public_url, read, revision},
};
use anyhow::{Result, anyhow, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    io::{Read, Seek},
    process::Stdio,
    time::{Duration, Instant},
};
use ureq::{
    Agent, Body,
    http::Response,
    tls::{RootCerts, TlsConfig},
};
use url::Url;
use wait_timeout::ChildExt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Reach,
    Native,
    Bearer,
    Basic,
}

fn agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .user_agent(concat!("Repositor/", env!("CARGO_PKG_VERSION")))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn failure(e: ureq::Error) -> anyhow::Error {
    anyhow!(
        "{}",
        match e {
            ureq::Error::Timeout(_) => "Request timed out",
            ureq::Error::HostNotFound => "DNS lookup failed",
            ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "TLS verification or handshake failed",
            ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "Connection failed",
            _ => "HTTP request failed",
        }
    )
}

fn append(u: &mut Url, add: &str) {
    let path = format!("{}/{}", u.path().trim_end_matches('/'), add);
    u.set_path(&path);
}

pub fn destination(kind: Kind, r: &Remote, method: Method) -> Result<Url> {
    ensure!(
        !r.entry.protected,
        "Endpoint contains hidden or unresolved fields. Check it using its native client"
    );
    let mut u = public_url(&r.entry.url)?;
    match kind {
        Kind::Docker
            if method == Method::Basic
                && u.origin().ascii_serialization() == "https://registry-1.docker.io" =>
        {
            return Ok(Url::parse("https://hub.docker.com/v2/auth/token")?);
        }
        Kind::Docker => u.set_path("/v2/"),
        Kind::Conan if method != Method::Native => append(
            &mut u,
            match method {
                Method::Reach => "v1/ping",
                Method::Basic => "v2/users/authenticate",
                _ => "v2/users/check_credentials",
            },
        ),
        Kind::Cargo if r.entry.url.starts_with("sparse+") => append(&mut u, "config.json"),
        Kind::Helm => append(&mut u, "index.yaml"),
        Kind::Npm | Kind::Pnpm | Kind::Yarn | Kind::Bun
            if matches!(method, Method::Bearer | Method::Basic) =>
        {
            append(&mut u, "-/whoami")
        }
        _ => {}
    }
    Ok(u)
}

fn summary(code: u16) -> String {
    match code {
        200..=299 => format!("Reachable · HTTP {code}"),
        300..=399 => format!("Reachable · redirect {code}"),
        401 | 403 => format!("Reachable · access restricted ({code})"),
        404 => "Host reachable · endpoint missing (404)".into(),
        _ => format!("Host replied · HTTP {code}"),
    }
}

fn field(response: &mut Response<Body>, path: &str) -> bool {
    response
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_to_vec()
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|v| v[path].as_str().is_some_and(|v| !v.is_empty()))
}

fn native(c: &Context, k: Kind, r: &Remote, u: &Url) -> Result<String> {
    let scratch = tempfile::tempdir()?;
    let mut cmd = match k {
        Kind::Conan => {
            ensure!(
                simple_name(&r.entry.name),
                "Conan auth requires an exact remote name"
            );
            let s = r
                .source
                .as_ref()
                .ok_or_else(|| anyhow!("Choose a configured Conan remote"))?;
            ensure!(
                read(&s.path)?.as_deref().map(revision) == Some(r.rev),
                "Remote config changed. Refresh first"
            );
            let mut cmd = c.native("conan")?;
            cmd.current_dir(scratch.path()).args([
                "remote",
                "auth",
                &r.entry.name,
                "--strict",
                "--force",
                "-f",
                "json",
                "-cc",
                "core:non_interactive=True",
            ]);
            cmd
        }
        Kind::Docker | Kind::Nuget => {
            let status = agent()
                .get(u.as_str())
                .call()
                .map_err(failure)?
                .status()
                .as_u16();
            match status {
                401 | 403 => {}
                200..=299 => return Ok("Public read · credential validity unknown".into()),
                _ => return Ok(format!("Inconclusive · anonymous HTTP {status}")),
            }
            if k == Kind::Docker {
                let mut cmd = c.native("docker")?;
                // A pipe (not /dev/null, which some clients classify as a terminal)
                // makes the CLI's interactive and device-code fallbacks unavailable.
                let host = if u.origin().ascii_serialization() == "https://registry-1.docker.io" {
                    "docker.io"
                } else {
                    &u[url::Position::BeforeHost..url::Position::AfterPort]
                };
                cmd.current_dir(scratch.path()).args(["login", host]);
                cmd
            } else {
                let mut cmd = c.native("dotnet")?;
                cmd.current_dir(&c.cwd)
                    .args([
                        "package",
                        "search",
                        "repositor-feed-check",
                        "--take",
                        "1",
                        "--source",
                        u.as_str(),
                        "--format",
                        "json",
                    ])
                    .env("NUGET_HTTP_CACHE_PATH", scratch.path())
                    .env("DOTNET_NOLOGO", "1")
                    .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
                    .env("DOTNET_SKIP_FIRST_TIME_EXPERIENCE", "1");
                if let Some(s) = &r.source {
                    ensure!(
                        read(&s.path)?.as_deref().map(revision) == Some(r.rev),
                        "Feed config changed. Refresh first"
                    );
                    if s.scope == "Mono user" {
                        cmd.arg("--configfile").arg(&s.path);
                    }
                }
                cmd
            }
        }
        Kind::Npm | Kind::Pnpm | Kind::Bun => {
            let mut cmd = c.native("npm")?;
            cmd.current_dir(&c.cwd)
                .args([
                    "profile",
                    "get",
                    "name",
                    "--registry",
                    u.as_str(),
                    "--fetch-retries=0",
                    "--fetch-timeout=8000",
                    "--prefer-online",
                    "--offline=false",
                    "--logs-max=0",
                    "--cache",
                ])
                .arg(scratch.path());
            cmd
        }
        _ => bail!("Use Bearer or Basic for this client"),
    };
    let mut output = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(output.try_clone()?)
        .spawn()?;
    drop(child.stdin.take());
    let status = match child.wait_timeout(Duration::from_secs(12))? {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Native credential check timed out");
        }
    };
    ensure!(
        status.success(),
        "Client could not verify access. Check login, server support and connectivity"
    );
    output.rewind()?;
    let mut data = Vec::new();
    output.take(64 * 1024).read_to_end(&mut data)?;
    if k == Kind::Nuget {
        let data: Value = serde_json::from_slice(&data)
            .map_err(|_| anyhow!("Unexpected SDK response. Check the .NET SDK version"))?;
        ensure!(
            data["problems"].as_array().is_some_and(|v| v.is_empty())
                && data["searchResult"].as_array().is_some_and(|v| {
                    v.len() == 1
                        && v[0]["packages"].is_array()
                        && v[0]
                            .get("problems")
                            .is_none_or(|p| p.as_array().is_some_and(Vec::is_empty))
                }),
            "NuGet could not read the selected feed"
        );
        return Ok("Verified · NuGet could read the protected feed".into());
    }
    if k == Kind::Docker {
        ensure!(
            String::from_utf8_lossy(&data)
                .lines()
                .any(|l| l.trim() == "Login Succeeded"),
            "Docker did not confirm registry login"
        );
        return Ok("Docker confirmed login for this registry".into());
    }
    if k == Kind::Conan {
        let v: Value = serde_json::from_slice(&data)
            .map_err(|_| anyhow!("Conan returned an unexpected auth result"))?;
        ensure!(
            v[&r.entry.name]["user"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "Conan did not confirm an authenticated user"
        );
        Ok("Verified · Conan session (may have refreshed)".into())
    } else {
        ensure!(
            !data.iter().all(u8::is_ascii_whitespace),
            "npm did not return a profile"
        );
        Ok("Verified · npm profile readable".into())
    }
}

fn manual(a: &Agent, k: Kind, u: &Url, method: Method, secret: &str) -> Result<String> {
    ensure!(
        !secret.is_empty() && !secret.chars().any(char::is_control),
        "Enter a single-line credential"
    );
    let pair = if method == Method::Basic {
        Some(
            secret
                .split_once(':')
                .filter(|(u, p)| !u.is_empty() && !p.is_empty())
                .ok_or_else(|| anyhow!("Use username:token for Basic authentication"))?,
        )
    } else {
        None
    };
    let hub = k == Kind::Docker
        && method == Method::Basic
        && u.as_str() == "https://hub.docker.com/v2/auth/token";
    let npm = matches!(k, Kind::Npm | Kind::Bun | Kind::Pnpm | Kind::Yarn);
    if !hub && !npm {
        let anon = a.get(u.as_str()).call().map_err(failure)?.status().as_u16();
        match anon {
            401 | 403 => {}
            200..=299 => return Ok("Public read · credential validity unknown".into()),
            _ => return Ok(format!("Inconclusive · anonymous HTTP {anon}")),
        }
    }
    let mut resp = if hub {
        let (id, key) = pair.unwrap();
        a.post(u.as_str())
            .header("Content-Type", "application/json")
            .send(serde_json::json!({"identifier":id,"secret":key}).to_string())
            .map_err(failure)?
    } else {
        let auth = if pair.is_some() {
            format!("Basic {}", STANDARD.encode(secret))
        } else if k == Kind::Cargo {
            secret.into()
        } else {
            format!("Bearer {secret}")
        };
        a.get(u.as_str())
            .header("Authorization", &auth)
            .call()
            .map_err(failure)?
    };
    let code = resp.status().as_u16();
    Ok(match code {
        200..=299 if hub && field(&mut resp, "access_token") => {
            "Verified · Docker Hub accepted credential".into()
        }
        200..=299 if npm && field(&mut resp, "username") => {
            "Verified · registry returned an identity".into()
        }
        200..=299 if hub || npm => "Inconclusive · missing identity in response".into(),
        200..=299 => "Verified · protected endpoint accepted read access".into(),
        401 => "Credential rejected (401)".into(),
        403 => "Access denied (403) · check token scope".into(),
        _ => format!("Inconclusive · HTTP {code}"),
    })
}

pub fn run(c: &Context, k: Kind, r: &Remote, method: Method, secret: &str) -> Result<String> {
    if let Some(path) = crate::nuget::selected_folder(c, k, r) {
        ensure!(method == Method::Reach, "Folder feeds use your OS account");
        if c.demo {
            return Ok("Demo · folder check is offline".into());
        }
        std::fs::read_dir(path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => anyhow!("Feed folder was not found"),
            std::io::ErrorKind::PermissionDenied => anyhow!("Access denied by the filesystem"),
            _ => anyhow!("Feed folder could not be opened · {err}"),
        })?;
        return Ok("Reachable · feed folder readable with your OS account".into());
    }
    let u = destination(k, r, method)?;
    ensure!(
        method == Method::Reach || r.entry.enabled,
        "Enable the repository before checking its login"
    );
    ensure!(
        method == Method::Reach || u.scheme() == "https",
        "Credentials require HTTPS"
    );
    if c.demo {
        return Ok("Demo · network checks are offline".into());
    }
    if method == Method::Native {
        return native(c, k, r, &u);
    }
    let a = agent();
    if method == Method::Reach {
        let start = Instant::now();
        let response = a.get(u.as_str()).call().map_err(failure)?;
        return Ok(format!(
            "{} · {} ms",
            summary(response.status().as_u16()),
            start.elapsed().as_millis()
        ));
    }
    manual(&a, k, &u, method, secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };
    #[test]
    fn public_responses_never_prove_token_validity() -> Result<()> {
        let l = TcpListener::bind("127.0.0.1:0")?;
        let u = Url::parse(&format!("http://{}/", l.local_addr()?))?;
        let server = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut lines = BufReader::new(&s).lines();
            assert!(
                !lines
                    .by_ref()
                    .map_while(|l| l.ok())
                    .take_while(|l| !l.is_empty())
                    .any(|l| l.to_lowercase().starts_with("authorization:"))
            );
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
        });
        assert!(manual(&agent(), Kind::Nuget, &u, Method::Bearer, "fixture")?.contains("unknown"));
        server.join().unwrap();
        Ok(())
    }
    #[test]
    fn protected_reads_distinguish_accepted_and_denied() -> Result<()> {
        for (code, expected) in [
            (200, "Verified"),
            (401, "rejected"),
            (403, "denied"),
            (302, "Inconclusive"),
        ] {
            let l = TcpListener::bind("127.0.0.1:0")?;
            let u = Url::parse(&format!("http://{}/", l.local_addr()?))?;
            let server = thread::spawn(move || {
                for n in [401, code] {
                    let (mut s, _) = l.accept().unwrap();
                    let head: Vec<_> = BufReader::new(&s)
                        .lines()
                        .map_while(|l| l.ok())
                        .take_while(|l| !l.is_empty())
                        .collect();
                    let auth = head
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case("authorization: bearer fixture"));
                    if n != 401 {
                        assert!(auth);
                    }
                    write!(
                        s,
                        "HTTP/1.1 {n} Result\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                    )
                    .unwrap();
                }
            });
            assert!(
                manual(&agent(), Kind::Nuget, &u, Method::Bearer, "fixture")?.contains(expected)
            );
            server.join().unwrap();
        }
        Ok(())
    }
}
