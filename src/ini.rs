use std::ops::Range;

pub struct Item {
    pub section: String,
    pub key: String,
    pub value: String,
    pub range: Range<usize>,
}

// pip and .pypirc use indented continuation lines. npmrc and Git do not.
pub fn items(text: &str, multiline: bool) -> Vec<Item> {
    let mut section = String::new();
    let mut out = Vec::<Item>::new();
    let mut offset = 0;
    let mut active: Option<(usize, usize)> = None;
    for raw in text.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.trim();
        if line.starts_with([';', '#']) || line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().into();
            active = None;
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if multiline
            && let Some((idx, base)) = active
            && indent > base
        {
            out[idx].value.push(' ');
            out[idx].value.push_str(line);
            out[idx].range.end = offset;
            continue;
        }
        let sep = if multiline {
            line.find(['=', ':'])
        } else {
            line.find('=')
        };
        if let Some(pos) = sep {
            let key = line[..pos].trim().to_owned();
            let value = line[pos + 1..].trim().to_owned();
            active = Some((out.len(), indent));
            out.push(Item {
                section: section.clone(),
                key,
                value,
                range: start..offset,
            });
        } else {
            active = None;
        }
    }
    out
}
