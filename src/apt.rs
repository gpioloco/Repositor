use crate::{edit::Change, ini, inventory::Entry, sources::Format};
use anyhow::{Result, anyhow, ensure};

fn list_uri(line: &str) -> Option<(&str, bool)> {
    let line = line.trim_start();
    let body = line.trim_start_matches('#').trim_start();
    let (kind, rest) = body.split_once(char::is_whitespace)?;
    if !matches!(kind, "deb" | "deb-src") {
        return None;
    }
    let rest = rest.trim_start();
    let rest = if rest.starts_with('[') {
        rest.split_once(']')?.1
    } else {
        rest
    };
    Some((rest.split_whitespace().next()?, !line.starts_with('#')))
}

pub fn rows(f: Format, data: &str, out: &mut Vec<Entry>) {
    if f == Format::AptList {
        for (i, line) in data.lines().enumerate() {
            if let Some((url, on)) = list_uri(line) {
                let mut e = Entry::new("APT source", url);
                e.key = i.to_string();
                e.editable = true;
                e.enabled = on;
                e.toggle = true;
                out.push(e);
            }
        }
        return;
    }
    for (i, block) in data.replace("\r\n", "\n").split("\n\n").enumerate() {
        let fields = ini::items(block, true);
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.key.eq_ignore_ascii_case(name))
                .map(|f| f.value.as_str())
                .unwrap_or("")
        };
        for (j, url) in field("URIs").split_whitespace().enumerate() {
            let mut e = Entry::new(field("Suites"), url);
            e.key = format!("{i}.{j}");
            e.editable = true;
            e.toggle = true;
            e.enabled = !field("Enabled").eq_ignore_ascii_case("no");
            out.push(e);
        }
    }
}

pub fn change(
    f: Format,
    data: &str,
    key: &str,
    url: &str,
    ch: &Change,
    old: Option<&Entry>,
) -> Result<String> {
    let nl = if data.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = data.replace("\r\n", "\n");
    if matches!(ch, Change::Add { .. }) {
        let mut words = key.split_whitespace();
        let suite = words
            .next()
            .ok_or_else(|| anyhow!("Enter a suite and components, such as stable main"))?;
        let components: Vec<_> = words.collect();
        ensure!(
            key.len() <= 240
                && key.split_whitespace().all(|w| w
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._/+".contains(&b))),
            "Invalid suite or component"
        );
        ensure!(
            suite.ends_with('/') == components.is_empty(),
            "Enter components for a distribution, or a suite ending in / for a flat repository"
        );
        if !result.is_empty() && !result.ends_with('\n') {
            result.push('\n');
        }
        if f == Format::AptList {
            result.push_str(&format!("deb {url} {key}\n"));
        } else {
            if !result.is_empty() && !result.ends_with("\n\n") {
                result.push('\n');
            }
            result.push_str(&format!("Types: deb\nURIs: {url}\nSuites: {suite}\n"));
            if !components.is_empty() {
                result.push_str(&format!("Components: {}\n", components.join(" ")));
            }
        }
    } else if f == Format::AptList {
        let mut lines: Vec<_> = result.split_inclusive('\n').map(str::to_owned).collect();
        let i = key.parse::<usize>()?;
        let line = lines
            .get_mut(i)
            .ok_or_else(|| anyhow!("Missing source line"))?;
        let (uri, on) = list_uri(line).ok_or_else(|| anyhow!("Missing source URI"))?;
        match ch {
            Change::Remove => {
                lines.remove(i);
            }
            Change::Toggle if on => line.insert_str(0, "# "),
            Change::Toggle => {
                *line = line
                    .trim_start()
                    .trim_start_matches('#')
                    .trim_start()
                    .to_string()
            }
            Change::SetUrl(_) => {
                let start = uri.as_ptr() as usize - line.as_ptr() as usize;
                line.replace_range(start..start + uri.len(), url);
            }
            _ => unreachable!(),
        }
        result = lines.concat();
    } else {
        let (block, uri) = key
            .split_once('.')
            .ok_or_else(|| anyhow!("Invalid APT entry"))?;
        let i = block.parse::<usize>()?;
        let mut blocks: Vec<_> = result.split("\n\n").map(str::to_owned).collect();
        let block = blocks
            .get_mut(i)
            .ok_or_else(|| anyhow!("Missing APT stanza"))?;
        let fields = ini::items(block, true);
        if matches!(ch, Change::Toggle) {
            let value = if old.is_some_and(|e| e.enabled) {
                "no"
            } else {
                "yes"
            };
            if let Some(v) = fields
                .iter()
                .find(|v| v.key.eq_ignore_ascii_case("Enabled"))
            {
                let end = if block[v.range.clone()].ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                block.replace_range(v.range.clone(), &format!("Enabled: {value}{end}"));
            } else {
                if !block.ends_with('\n') {
                    block.push('\n');
                }
                block.push_str(&format!("Enabled: {value}"));
            }
        } else {
            let field = fields
                .iter()
                .find(|v| v.key.eq_ignore_ascii_case("URIs"))
                .ok_or_else(|| anyhow!("Missing URIs field"))?;
            let mut urls: Vec<_> = field.value.split_whitespace().collect();
            let j = uri.parse::<usize>()?;
            ensure!(j < urls.len(), "Missing APT URI");
            if matches!(ch, Change::Remove) {
                urls.remove(j);
            } else {
                urls[j] = url;
            }
            if urls.is_empty() {
                blocks.remove(i);
            } else {
                let end = if block[field.range.clone()].ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                block.replace_range(
                    field.range.clone(),
                    &format!("URIs: {}{end}", urls.join(" ")),
                );
            }
        }
        result = blocks.join("\n\n");
        if !result.is_empty() && data.ends_with('\n') && !result.ends_with('\n') {
            result.push('\n');
        }
    }
    Ok(result.replace('\n', nl))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_one_uri_preserves_the_signing_policy_and_other_sources() -> Result<()> {
        let data = "Types: deb\r\nURIs: https://one.example/debian\r\n https://two.example/debian\r\nSuites: stable\r\nComponents: main\r\nSigned-By: /etc/keys/vendor.gpg\r\n";
        let mut entries = Vec::new();
        rows(Format::Deb822, data, &mut entries);
        let e = &entries[1];
        let saved = change(Format::Deb822, data, &e.key, "", &Change::Remove, Some(e))?;
        assert!(saved.contains("URIs: https://one.example/debian\r\n"));
        assert!(!saved.contains("two.example"));
        assert!(saved.contains("Signed-By: /etc/keys/vendor.gpg\r\n"));
        Ok(())
    }
}
