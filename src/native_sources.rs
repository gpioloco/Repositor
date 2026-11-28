use crate::{
    catalog::{Context, Kind},
    edit::{Change, simple_name},
    inventory::{Remote, public_url, read, revision},
    sources::{Format, Source},
};
use anyhow::{Result, anyhow, bail, ensure};
use std::{
    io::{Read, Seek},
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

pub fn invoke(mut cmd: Command, seconds: u64) -> Result<Vec<u8>> {
    let mut output = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("Package manager timed out");
    };
    ensure!(
        status.success(),
        "Package manager returned {status}. Check the native command and permissions"
    );
    output.rewind()?;
    let mut bytes = Vec::new();
    output.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1024 * 1024, "Client output too large");
    Ok(bytes)
}

pub fn supports_add(k: Kind) -> bool {
    matches!(k, Kind::Winget | Kind::Scoop | Kind::Flatpak | Kind::Brew)
}
pub fn can_edit(r: &Remote) -> bool {
    !r.entry.protected
        && r.source
            .as_ref()
            .is_some_and(|s| matches!(s.format, Format::Scoop | Format::Brew | Format::Flatpak))
}
pub fn tap_name(s: &Source) -> Option<String> {
    let tap = s.path.ancestors().nth(2)?;
    let owner = tap.parent()?.file_name()?.to_str()?;
    let dir = tap.file_name()?.to_str()?;
    Some(format!(
        "{owner}/{}",
        dir.strip_prefix("homebrew-")
            .or_else(|| dir.strip_prefix("linuxbrew-"))
            .unwrap_or(dir)
    ))
}
pub fn change(
    c: &Context,
    k: Kind,
    r: Option<&Remote>,
    ch: &Change,
    option: &str,
) -> Result<String> {
    if matches!(k, Kind::Winget | Kind::Scoop) {
        return crate::windows_managers::native(c, k, r, ch, option);
    }
    ensure!(!c.demo, "Native actions are offline in demo mode");
    let s = r.and_then(|r| r.source.as_ref());
    if let (Some(row), Some(file)) = (r, s) {
        ensure!(
            read(&file.path)?.as_deref().map(revision) == Some(row.rev),
            "Source changed. Refresh and retry"
        );
    }
    let name = match ch {
        Change::Add { name, .. } => name,
        _ => &r.ok_or_else(|| anyhow!("Select a repository"))?.entry.name,
    };
    match ch {
        Change::Add { url, .. } | Change::SetUrl(url) => {
            public_url(url)?;
        }
        _ => {}
    }
    let mut cmd = match k {
        Kind::Brew => {
            ensure!(
                name.split_once('/')
                    .is_some_and(|(o, n)| simple_name(o) && simple_name(n)),
                "Enter a tap as owner/repository"
            );
            if let Change::SetUrl(url) = ch {
                let repo = s
                    .and_then(|s| s.path.ancestors().nth(2))
                    .ok_or_else(|| anyhow!("Missing tap checkout"))?;
                let mut git = c.native("git")?;
                git.current_dir(repo)
                    .args(["remote", "set-url", "origin", url]);
                invoke(git, 12)?;
                return Ok("Tap origin updated".into());
            }
            let mut cmd = c.native("brew")?;
            match ch {
                Change::Add { url, .. } => {
                    cmd.args(["tap", name, url]);
                }
                Change::Remove => {
                    cmd.args(["untap", name]);
                }
                _ => bail!("Homebrew has no per-tap enabled flag"),
            }
            cmd.env("HOMEBREW_NO_AUTO_UPDATE", "1")
                .env("GIT_TERMINAL_PROMPT", "0");
            cmd
        }
        Kind::Flatpak => {
            ensure!(simple_name(name), "Use a simple Flatpak remote name");
            let scope = match s
                .map(|s| s.scope)
                .unwrap_or(option)
                .to_ascii_lowercase()
                .as_str()
            {
                "user" => "--user",
                "system" => "--system",
                _ => bail!("Choose user or system"),
            };
            let mut cmd = c.native("flatpak")?;
            match ch {
                Change::Add { url, .. } => {
                    cmd.args(["remote-add", scope, name, url]);
                }
                Change::SetUrl(url) => {
                    cmd.args(["remote-modify", scope, &format!("--url={url}"), name]);
                }
                Change::Remove => {
                    cmd.args(["remote-delete", scope, name]);
                }
                Change::Toggle => {
                    cmd.args([
                        "remote-modify",
                        scope,
                        if r.unwrap().entry.enabled {
                            "--disable"
                        } else {
                            "--enable"
                        },
                        name,
                    ]);
                }
            }
            cmd
        }
        _ => bail!("Unknown native repository operation"),
    };
    cmd.current_dir(&c.home);
    invoke(cmd, 90)?;
    Ok("Source list updated".into())
}
