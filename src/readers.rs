use crate::{
    catalog::{Context, Kind},
    ini,
    inventory::{Entry, read},
    sources::{Format as F, Source},
};
use anyhow::{Result, anyhow, ensure};
use serde_json::Value as V;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

fn row(out: &mut Vec<Entry>, name: &str, url: &str, edit: bool) {
    if !url.trim().is_empty() {
        let mut r = Entry::new(name, url);
        r.editable = edit;
        out.push(r);
    }
}

fn array_rows(out: &mut Vec<Entry>, val: &V, field: &str, edit: bool) {
    for (i, item) in val.as_array().into_iter().flatten().enumerate() {
        if let Some(url) = item[field].as_str() {
            let fallback = format!("Index {}", i + 1);
            let name = item["name"].as_str().unwrap_or(&fallback);
            row(out, name, url, edit && item["name"].is_string());
        }
    }
}

fn toml_rows(k: Kind, f: F, d: &V, out: &mut Vec<Entry>) {
    match f {
        F::Cargo => {
            for (n, v) in d["registries"].as_object().into_iter().flatten() {
                if let Some(u) = v["index"].as_str() {
                    row(out, n, u, true);
                }
            }
            for (n, v) in d["source"].as_object().into_iter().flatten() {
                for key in [
                    "registry",
                    "git",
                    "directory",
                    "local-registry",
                    "replace-with",
                ] {
                    if let Some(u) = v[key].as_str() {
                        row(out, &format!("{n} · {key}"), u, false);
                    }
                }
            }
        }
        F::Pyproject if k == Kind::Poetry => {
            array_rows(out, &d["tool"]["poetry"]["source"], "url", true)
        }
        F::Uv | F::Pyproject => {
            let d = if f == F::Uv { d } else { &d["tool"]["uv"] };
            array_rows(out, &d["index"], "url", true);
            for key in ["index-url", "extra-index-url"] {
                if let Some(v) = d[key].as_str() {
                    row(out, key, v, false);
                }
                for v in strings(&d[key]) {
                    row(out, key, v, false);
                }
            }
        }
        F::Poetry => {
            for (n, v) in d["repositories"].as_object().into_iter().flatten() {
                if let Some(u) = v["url"].as_str() {
                    row(out, n, u, true);
                }
            }
        }
        F::Bun => {
            let registry = |v: &V| v.as_str().or_else(|| v["url"].as_str()).map(String::from);
            if let Some(u) = registry(&d["install"]["registry"]) {
                row(out, "registry", &u, d["install"]["registry"].is_string());
            }
            for (n, v) in d["install"]["scopes"].as_object().into_iter().flatten() {
                if let Some(u) = registry(v) {
                    row(out, n, &u, v.is_string());
                }
            }
        }
        _ => {}
    }
}

fn strings(v: &V) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(V::as_str)
}

fn structured(f: F, d: &V, out: &mut Vec<Entry>) -> Result<()> {
    match f {
        F::Conan => {
            let entries = d["remotes"]
                .as_array()
                .ok_or_else(|| anyhow!("Missing remotes array"))?;
            for v in entries {
                if let (Some(n), Some(u)) = (v["name"].as_str(), v["url"].as_str()) {
                    let mut r = Entry::new(n, u);
                    r.editable = true;
                    r.toggle = true;
                    r.enabled = !v["disabled"].as_bool().unwrap_or(false);
                    out.push(r);
                }
            }
        }
        F::Docker => {
            let mut seen = HashSet::new();
            for key in ["auths", "credHelpers"] {
                for host in d[key].as_object().into_iter().flatten().map(|(h, _)| h) {
                    if !seen.insert(host) {
                        continue;
                    }
                    let raw = if matches!(
                        host.as_str(),
                        "https://index.docker.io/v1/" | "index.docker.io" | "docker.io"
                    ) {
                        "https://registry-1.docker.io/".to_owned()
                    } else if host.contains("://") {
                        host.to_owned()
                    } else {
                        format!("https://{host}/")
                    };
                    let name = url::Url::parse(&raw)
                        .ok()
                        .and_then(|u| u.host_str().map(String::from))
                        .unwrap_or_else(|| "Registry".into());
                    row(out, &name, &raw, false);
                }
            }
        }
        F::Mirrors => {
            for (i, u) in strings(&d["registry-mirrors"]).enumerate() {
                row(out, &format!("Mirror {}", i + 1), u, true);
            }
        }
        F::Composer => {
            let repos = &d["repositories"];
            for (name, v) in repos.as_object().into_iter().flatten() {
                if let Some(u) = v["url"].as_str() {
                    row(
                        out,
                        name,
                        u,
                        v["type"] == "composer" && v.get("options").is_none(),
                    );
                }
            }
            for (i, v) in repos.as_array().into_iter().flatten().enumerate() {
                if let Some(u) = v["url"].as_str() {
                    row(
                        out,
                        &format!("{} {}", v["type"].as_str().unwrap_or("Source"), i + 1),
                        u,
                        false,
                    );
                }
            }
        }
        F::Helm => {
            for repo in d["repositories"].as_array().into_iter().flatten() {
                if let (Some(n), Some(u)) = (repo["name"].as_str(), repo["url"].as_str()) {
                    let bound = ["username", "password", "certFile", "keyFile"]
                        .iter()
                        .any(|k| repo[*k].as_str().is_some_and(|v| !v.is_empty()));
                    row(out, n, u, !bound);
                }
            }
        }
        F::Gem => {
            for (i, u) in strings(&d[":sources"])
                .chain(strings(&d["sources"]))
                .enumerate()
            {
                let mut r = Entry::new("Gem source", u);
                r.key = format!("source#{i}");
                r.editable = true;
                out.push(r);
            }
        }
        F::Conda => {
            for key in ["channels", "default_channels"] {
                for (i, n) in strings(&d[key]).enumerate() {
                    let alias = d["channel_alias"]
                        .as_str()
                        .unwrap_or("https://conda.anaconda.org");
                    let u = if n.contains("://") || matches!(n, "defaults" | "nodefaults" | "local")
                    {
                        n.to_owned()
                    } else {
                        format!("{}/{n}", alias.trim_end_matches('/'))
                    };
                    let mut r = Entry::new(key, &u);
                    r.key = format!("{key}#{i}");
                    r.editable =
                        key == "channels" && !matches!(n, "defaults" | "nodefaults" | "local");
                    out.push(r);
                }
            }
            for (n, u) in d["custom_channels"].as_object().into_iter().flatten() {
                if let Some(u) = u.as_str() {
                    row(out, n, &format!("{}/{n}", u.trim_end_matches('/')), false);
                }
            }
        }
        F::Yarn => {
            for key in [
                "npmRegistryServer",
                "npmPublishRegistry",
                "npmAuditRegistry",
            ] {
                if let Some(u) = d[key].as_str() {
                    row(out, key, u, true);
                }
            }
            for (n, v) in d["npmScopes"].as_object().into_iter().flatten() {
                for key in ["npmRegistryServer", "npmPublishRegistry"] {
                    if let Some(u) = v[key].as_str() {
                        row(
                            out,
                            &format!(
                                "@{n}:{}",
                                if key == "npmPublishRegistry" {
                                    "publish"
                                } else {
                                    "registry"
                                }
                            ),
                            u,
                            true,
                        );
                    }
                }
            }
            for (key, _) in d["npmRegistries"].as_object().into_iter().flatten() {
                let u = if key.starts_with("//") {
                    format!("https:{key}")
                } else {
                    key.clone()
                };
                row(out, "Registry override", &u, false);
            }
        }
        F::Pnpm => {
            for (key, v) in d.as_object().into_iter().flatten() {
                if key == "registry" || key.ends_with(":registry") {
                    if let Some(u) = v.as_str() {
                        row(out, key, u, true);
                    }
                } else if key == "registries" {
                    for (n, v) in v.as_object().into_iter().flatten() {
                        if let Some(u) = v.as_str() {
                            row(out, &format!("registries.{n}"), u, true);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn ini_rows(f: F, data: &str, out: &mut Vec<Entry>) {
    let entries = ini::items(data, matches!(f, F::Pip | F::Twine | F::Dnf));
    for item in &entries {
        let (n, k, v) = (
            item.section.as_str(),
            item.key.as_str(),
            item.value.as_str(),
        );
        match f {
            F::Npm
                if n.is_empty()
                    && (k == "registry" || (k.starts_with('@') && k.ends_with(":registry"))) =>
            {
                row(out, k, v, true)
            }
            F::Pip if matches!(k, "index-url" | "extra-index-url" | "find-links") => {
                for (i, u) in v.split_whitespace().enumerate() {
                    let mut r = Entry::new(&format!("{n}.{k}"), u);
                    r.key = format!("{n}.{k}#{i}");
                    r.editable = true;
                    out.push(r);
                }
            }
            F::Twine if k == "repository" => row(out, n, v, true),
            F::Go if k == "GOPROXY" => {
                for (i, u) in v.split([',', '|']).enumerate() {
                    let mut r = Entry::new(k, u);
                    r.key = format!("proxy#{i}");
                    r.editable = !matches!(u, "direct" | "off" | "noproxy");
                    out.push(r);
                }
            }
            F::Brew if n == "remote \"origin\"" && k == "url" => row(out, "Tap origin", v, false),
            F::Flatpak if n.starts_with("remote \"") && k == "url" => {
                let name = n.trim_start_matches("remote \"").trim_end_matches('"');
                let mut r = Entry::new(name, v);
                r.toggle = true;
                r.enabled = !entries
                    .iter()
                    .any(|e| e.section == n && e.key == "xa.disable" && e.value == "true");
                out.push(r);
            }
            F::Dnf if matches!(k, "baseurl" | "metalink" | "mirrorlist") => {
                for u in v.split_whitespace() {
                    let mut r = Entry::new(n, u);
                    r.toggle = true;
                    r.enabled = !entries.iter().any(|e| {
                        e.section == n
                            && e.key == "enabled"
                            && matches!(e.value.as_str(), "0" | "false" | "no")
                    });
                    out.push(r);
                }
            }
            _ => {}
        }
    }
}

fn xml_rows(f: F, data: &str, out: &mut Vec<Entry>) -> Result<()> {
    let doc = roxmltree::Document::parse(data).map_err(|_| anyhow!("Invalid XML"))?;
    if f == F::Nuget {
        let disabled: Vec<_> = doc
            .descendants()
            .filter(|v| {
                v.has_tag_name("add")
                    && v.parent_element().is_some_and(|p| {
                        p.tag_name()
                            .name()
                            .eq_ignore_ascii_case("disabledPackageSources")
                    })
                    && v.attribute("value")
                        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            })
            .filter_map(|v| v.attribute("key"))
            .collect();
        for v in doc.descendants().filter(|v| {
            v.has_tag_name("add")
                && v.parent_element()
                    .is_some_and(|p| p.tag_name().name().eq_ignore_ascii_case("packageSources"))
        }) {
            if let (Some(n), Some(u)) = (v.attribute("key"), v.attribute("value")) {
                let mut r = Entry::new(n, u);
                r.enabled = !disabled.iter().any(|s| s.eq_ignore_ascii_case(n));
                r.editable = true;
                r.toggle = true;
                out.push(r);
            }
        }
    } else {
        for v in doc.descendants().filter(|v| {
            matches!(
                v.tag_name().name(),
                "repository" | "pluginRepository" | "mirror" | "snapshotRepository"
            )
        }) {
            let child = |key| {
                v.children()
                    .find(|v| v.has_tag_name(key))
                    .and_then(|v| v.text())
                    .map(str::trim)
            };
            if let Some(u) = child("url") {
                row(out, child("id").unwrap_or("Repository"), u, false);
            }
        }
    }
    Ok(())
}

fn apt(f: F, text: &str, out: &mut Vec<Entry>) {
    if f == F::AptList {
        for line in text.lines() {
            let l = line.trim_start();
            let body = l.trim_start_matches('#').trim_start();
            if !(body.starts_with("deb ") || body.starts_with("deb-src ")) {
                continue;
            }
            let body = body.split_once(']').map(|(_, r)| r).unwrap_or(body);
            if let Some(u) = body
                .split_whitespace()
                .find(|t| t.contains("://") || t.starts_with("file:"))
            {
                let mut r = Entry::new("APT source", u);
                r.enabled = !l.starts_with('#');
                out.push(r);
            }
        }
    } else {
        for (i, block) in text.replace("\r\n", "\n").split("\n\n").enumerate() {
            let fields = ini::items(block, true);
            let field = |key: &str| {
                fields
                    .iter()
                    .find(|p| p.key.eq_ignore_ascii_case(key))
                    .map(|p| p.value.as_str())
                    .unwrap_or("")
            };
            for u in field("URIs").split_whitespace() {
                let mut r = Entry::new(field("Suites"), u);
                r.key = i.to_string();
                r.toggle = true;
                r.enabled = !field("Enabled").eq_ignore_ascii_case("no");
                out.push(r);
            }
        }
    }
}

fn pacman(
    c: &Context,
    path: &Path,
    data: &str,
    mut section: String,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<Entry>,
) -> Result<()> {
    ensure!(seen.len() < 16, "Too many nested pacman includes");
    if !seen.insert(path.to_owned()) {
        return Ok(());
    }
    for line in data.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_owned();
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            match key.trim() {
                "Server" | "CacheServer" => {
                    row(out, &section, &val.trim().replace("$repo", &section), false)
                }
                "Include" => {
                    let val = val.trim();
                    let file = if let Some(sub) = val.strip_prefix("/etc/") {
                        c.etc.join(sub)
                    } else {
                        path.parent().unwrap_or(&c.etc).join(val)
                    };
                    for p in glob::glob(&file.to_string_lossy())
                        .into_iter()
                        .flatten()
                        .flatten()
                        .take(256)
                    {
                        if p.is_file()
                            && let Some(data) = read(&p)?
                        {
                            pacman(c, &p, &data, section.clone(), seen, out)?;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    seen.remove(path);
    Ok(())
}

pub fn parse(c: &Context, kind: Kind, s: &Source, data: &str) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    match s.format {
        F::Chocolatey => out = crate::windows_managers::chocolatey(data)?,
        F::Scoop => {
            for field in ini::items(data, false) {
                if field.section == "remote \"origin\"" && field.key == "url" {
                    row(
                        &mut out,
                        crate::windows_managers::bucket_name(s).unwrap_or("Bucket"),
                        &field.value,
                        false,
                    );
                }
            }
        }
        F::Vcpkg => {
            let json = serde_json::from_str(data).map_err(|_| anyhow!("Invalid vcpkg JSON"))?;
            out = crate::windows_managers::vcpkg(s, &json);
        }

        F::Cargo | F::Uv | F::Pyproject | F::Poetry | F::Bun => {
            let d = toml::from_str(data).map_err(|_| anyhow!("Invalid TOML"))?;
            toml_rows(kind, s.format, &d, &mut out);
        }
        F::Conan | F::Docker | F::Mirrors | F::Composer => {
            let d = serde_json::from_str(data).map_err(|_| anyhow!("Invalid JSON"))?;
            structured(s.format, &d, &mut out)?;
        }
        F::Yarn | F::Pnpm | F::Gem | F::Helm | F::Conda => {
            let d = serde_yaml_ng::from_str(data).map_err(|_| anyhow!("Invalid YAML"))?;
            structured(s.format, &d, &mut out)?;
        }
        F::Nuget | F::Maven => xml_rows(s.format, data, &mut out)?,
        F::AptList | F::Deb822 => apt(s.format, data, &mut out),
        F::Pacman => pacman(
            c,
            &s.path,
            data,
            String::new(),
            &mut HashSet::new(),
            &mut out,
        )?,
        F::YarnClassic => {
            for l in data.lines() {
                if let Some(u) = l.trim().strip_prefix("registry ") {
                    row(&mut out, "registry", u, false);
                }
            }
        }
        F::Gradle => {
            for line in data
                .lines()
                .map(str::trim)
                .filter(|l| !["//", "/*", "*"].iter().any(|prefix| l.starts_with(prefix)))
            {
                for (marker, name, u) in [
                    (
                        "mavenCentral()",
                        "Maven Central",
                        "https://repo.maven.apache.org/maven2/",
                    ),
                    (
                        "google()",
                        "Google Maven",
                        "https://dl.google.com/dl/android/maven2/",
                    ),
                    (
                        "gradlePluginPortal()",
                        "Gradle plugins",
                        "https://plugins.gradle.org/m2/",
                    ),
                ] {
                    if line.contains(marker) {
                        row(&mut out, name, u, false);
                    }
                }
                if line.contains("url") {
                    for u in line
                        .split(['"', '\''])
                        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                    {
                        row(&mut out, "Maven repository", u, false);
                    }
                }
            }
        }
        f => ini_rows(f, data, &mut out),
    }
    Ok(out)
}
