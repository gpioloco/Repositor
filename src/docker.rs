use crate::{
    catalog::Context,
    inventory::{public_url, read, revision},
    storage,
};
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

pub fn host(input: &str) -> Result<String> {
    let raw = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let u = public_url(&raw)?;
    ensure!(
        u.scheme() == "https" && u.path() == "/",
        "Use an HTTPS registry host, optionally with a port"
    );
    let h = &u[url::Position::BeforeHost..url::Position::AfterPort];
    ensure!(!h.starts_with('-'), "Invalid registry host");
    Ok(if matches!(h, "registry-1.docker.io" | "index.docker.io") {
        "docker.io"
    } else {
        h
    }
    .into())
}

pub fn login(c: &Context, registry: &str, creds: Option<(&str, &str)>) -> Result<String> {
    let host = host(registry)?;
    if let Some((user, token)) = creds {
        ensure!(
            !user.is_empty() && !user.starts_with('-') && !user.chars().any(char::is_control),
            "Enter a Docker username"
        );
        ensure!(
            !token.is_empty() && token.len() < 4096 && !token.chars().any(char::is_control),
            "Enter a single-line token"
        );
    }
    if c.demo {
        let path = c.home.join(".docker/config.json");
        storage::update(&path, read(&path)?.as_deref().map(revision), false, |s| {
            let mut d: Value = serde_json::from_str(s)?;
            let t = d["auths"]
                .as_object_mut()
                .ok_or_else(|| anyhow!("Invalid demo registry list"))?;
            let key = if host == "docker.io" {
                "https://index.docker.io/v1/"
            } else {
                &host
            };
            if creds.is_some() {
                t.insert(key.into(), json!({}));
            } else {
                t.remove(key);
            }
            Ok(serde_json::to_string_pretty(&d)?)
        })?;
        return Ok("Demo registry list updated".into());
    }
    let exe = c
        .program("docker")
        .ok_or_else(|| anyhow!("Docker CLI is required"))?;
    let mut cmd = Command::new(exe);
    if let Some((u, _)) = creds {
        cmd.args(["login", &host, "--username", u, "--password-stdin"]);
    } else {
        cmd.args(["logout", &host]);
    }
    let mut child = cmd
        .current_dir(&c.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some((_, token)) = creds
        && let Some(mut input) = child.stdin.take()
        && writeln!(input, "{token}").is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        bail!("Docker could not read the credential");
    }
    drop(child.stdin.take());
    let Some(status) = child.wait_timeout(Duration::from_secs(15))? else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("Docker operation timed out");
    };
    ensure!(
        status.success(),
        "Docker could not update this login. Check registry access and the credential helper"
    );
    Ok(if creds.is_some() {
        "Docker login saved"
    } else {
        "Docker logout completed"
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docker_aliases_and_authorities() {
        for alias in [
            "docker.io",
            "https://registry-1.docker.io/",
            "index.docker.io",
        ] {
            assert_eq!(host(alias).unwrap(), "docker.io");
        }
        assert_eq!(
            host("registry.example:5000").unwrap(),
            "registry.example:5000"
        );
        for invalid in [
            "http://registry.example",
            "https://user:pass@registry.example",
            "example.org/v2",
            "--help",
        ] {
            assert!(host(invalid).is_err());
        }
    }
}
