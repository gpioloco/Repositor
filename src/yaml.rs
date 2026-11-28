use crate::{edit::Change, sources::Format};
use anyhow::{Result, anyhow, ensure};
use serde_json::Value;
use yaml_edit::{Document, Mapping, Sequence};

fn map(parent: &Mapping, key: &str) -> Result<Mapping> {
    if parent.get(key).is_none() {
        parent.set(key, Mapping::new());
    }
    parent
        .get(key)
        .and_then(|n| n.as_mapping().cloned())
        .ok_or_else(|| anyhow!("Expected a YAML mapping"))
}

fn change_key(root: &Mapping, key: &str, url: &str, ch: &Change) -> Result<()> {
    if matches!(ch, Change::Add { .. }) {
        ensure!(root.get(key).is_none(), "Registry already exists");
    }
    if matches!(ch, Change::Remove) {
        root.remove(key);
    } else {
        root.set(key, url);
    }
    Ok(())
}

pub fn change(f: Format, data: &str, name: &str, url: &str, ch: &Change) -> Result<String> {
    let doc = if data.trim().is_empty() {
        Document::new_mapping()
    } else {
        data.parse().map_err(|_| anyhow!("Invalid YAML"))?
    };
    let root = doc
        .as_mapping()
        .ok_or_else(|| anyhow!("Expected a YAML mapping"))?;
    match f {
        Format::Pnpm => {
            if let Some(key) = name.strip_prefix("registries.") {
                change_key(&map(&root, "registries")?, key, url, ch)?;
            } else if name == "registry" || (name.starts_with('@') && name.ends_with(":registry")) {
                change_key(&root, name, url, ch)?;
            } else {
                anyhow::bail!("Use registry or @scope:registry");
            }
        }
        Format::Yarn => {
            if let Some((scope, field)) = name.strip_prefix('@').and_then(|s| s.split_once(':')) {
                ensure!(
                    !scope.is_empty() && matches!(field, "registry" | "publish"),
                    "Use @scope:registry or @scope:publish"
                );
                let scope = map(&map(&root, "npmScopes")?, scope)?;
                ensure!(
                    scope.get("npmAuthToken").is_none() && scope.get("npmAuthIdent").is_none(),
                    "This scope has bound credentials. Update it in Yarn"
                );
                change_key(
                    &scope,
                    if field == "publish" {
                        "npmPublishRegistry"
                    } else {
                        "npmRegistryServer"
                    },
                    url,
                    ch,
                )?;
            } else {
                ensure!(
                    matches!(
                        name,
                        "npmRegistryServer" | "npmPublishRegistry" | "npmAuditRegistry"
                    ),
                    "Use npmRegistryServer or @scope:registry"
                );
                ensure!(
                    root.get("npmAuthToken").is_none() && root.get("npmAuthIdent").is_none(),
                    "This file has a global credential. Update it in Yarn"
                );
                change_key(&root, name, url, ch)?;
            }
        }
        Format::Gem | Format::Conda | Format::Helm => {
            let key = match f {
                Format::Gem if root.get("sources").is_some() => "sources",
                Format::Gem => ":sources",
                Format::Helm => "repositories",
                _ => "channels",
            };
            if root.get(key).is_none() {
                let seq = Sequence::new();
                if f == Format::Gem {
                    seq.push("https://rubygems.org/");
                }
                if f == Format::Conda {
                    seq.push("defaults");
                }
                root.set(key, seq);
            }
            let seq = root
                .get(key)
                .and_then(|n| n.as_sequence().cloned())
                .ok_or_else(|| anyhow!("Expected a YAML list"))?;
            if f == Format::Helm {
                if matches!(ch, Change::Add { .. }) {
                    let row = Mapping::new();
                    row.set("name", name);
                    row.set("url", url);
                    seq.push(row);
                } else {
                    let (idx, row) = (0..seq.len())
                        .filter_map(|i| Some((i, seq.get(i)?.as_mapping()?.clone())))
                        .find(|(_, r)| {
                            r.get("name")
                                .and_then(|v| v.as_scalar().map(|s| s.as_string()))
                                .as_deref()
                                == Some(name)
                        })
                        .ok_or_else(|| anyhow!("Missing Helm repository"))?;
                    if matches!(ch, Change::Remove) {
                        seq.remove(idx);
                    } else {
                        row.set("url", url);
                    }
                }
            } else if matches!(ch, Change::Add { .. }) {
                ensure!(
                    !(0..seq.len()).any(|i| seq
                        .get(i)
                        .and_then(|n| n.as_scalar().map(|s| s.as_string()))
                        .is_some_and(|s| s.trim_end_matches('/') == url.trim_end_matches('/'))),
                    "URL already exists"
                );
                seq.push(url);
            } else {
                let idx = name
                    .rsplit_once('#')
                    .and_then(|(_, s)| s.parse::<usize>().ok())
                    .filter(|i| *i < seq.len())
                    .ok_or_else(|| anyhow!("Missing URL in list"))?;
                if matches!(ch, Change::Remove) {
                    seq.remove(idx);
                } else {
                    seq.set(idx, url);
                }
            }
        }
        _ => unreachable!(),
    }
    let result = doc.to_string();
    let _: Value = serde_yaml_ng::from_str(&result)
        .map_err(|_| anyhow!("Could not preserve this YAML layout"))?;
    Ok(result)
}
