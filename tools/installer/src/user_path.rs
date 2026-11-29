use std::{env, ffi::OsString, fs::OpenOptions, io, path::Path};
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use winreg::{
    RegKey, RegValue,
    enums::{HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ},
    types::{FromRegValue, ToRegValue},
};

const OWNER: &str = "OwnedUserPath";

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn normalized(path: &str, expand: bool) -> String {
    let path = path.trim_matches('"');
    let mut expanded = None;
    if expand && path.contains('%') {
        let input: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // The Windows PATH can contain unexpanded references such as %LOCALAPPDATA%.
        let size = unsafe { ExpandEnvironmentStringsW(input.as_ptr(), std::ptr::null_mut(), 0) };
        let mut output = vec![0; size as usize];
        if size != 0
            && unsafe { ExpandEnvironmentStringsW(input.as_ptr(), output.as_mut_ptr(), size) }
                == size
        {
            expanded = String::from_utf16(&output[..size as usize - 1]).ok();
        }
    }
    expanded
        .as_deref()
        .unwrap_or(path)
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn path_entries(value: Option<&RegValue<'_>>) -> io::Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if !matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) || value.bytes.len() % 2 != 0 {
        return Err(io::Error::other("Unsupported user PATH registry value"));
    }
    let raw = OsString::from_reg_value(value)?
        .into_string()
        .map_err(|_| io::Error::other("Invalid Unicode in user PATH"))?;
    if raw.contains('\0') {
        return Err(io::Error::other("Unexpected null character in user PATH"));
    }
    let mut quoted = false;
    let entries: Vec<_> = raw
        .split(|c| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ';' && !quoted
        })
        .map(str::to_owned)
        .collect();
    if quoted {
        return Err(io::Error::other("Unclosed quotation mark in user PATH"));
    }
    Ok(entries)
}

fn write_path(key: &RegKey, value: Option<&RegValue<'_>>) -> io::Result<()> {
    match value {
        Some(value) => key.set_raw_value("Path", value),
        None => optional(key.delete_value("Path")).map(|_| ()),
    }
}

pub fn update(directory: &str, add: bool) -> io::Result<()> {
    let destination = Path::new(directory);
    if !destination.is_absolute() {
        return Err(io::Error::other(
            "Expected an absolute installation directory",
        ));
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(env::temp_dir().join("repositor-installer-path.lock"))?;
    lock.lock()?;

    let user = RegKey::predef(HKEY_CURRENT_USER);
    let (app, _) = user.create_subkey(r"Software\Repositor\Repositor")?;
    let owned: Option<String> = optional(app.get_value(OWNER))?;
    let target = normalized(directory, false);
    let owns_target = owned
        .as_deref()
        .is_some_and(|p| normalized(p, false) == target);
    if !add && !owns_target {
        return Ok(());
    }
    if add {
        std::fs::create_dir_all(destination)?;
        for name in ["rrr.exe", "repositor.exe"] {
            let binary = destination.join(name);
            if optional(std::fs::metadata(&binary))?.is_some_and(|m| !m.is_file()) {
                return Err(io::Error::other(format!(
                    "{} must be a file",
                    binary.display()
                )));
            }
        }
    }

    let (environment, _) = user.create_subkey("Environment")?;
    let original = optional(environment.get_raw_value("Path"))?;
    let expandable = original.as_ref().is_none_or(|v| v.vtype == REG_EXPAND_SZ);
    let mut entries = path_entries(original.as_ref())?;

    if add
        && owns_target
        && entries
            .iter()
            .any(|entry| normalized(entry, expandable) == target)
    {
        return Ok(());
    }
    // Remove a single literal entry that an earlier Setup added. Equivalent
    // user-supplied entries (including %VARIABLE% forms) belong to the user.
    if let Some(ref old) = owned
        && let Some(index) = entries
            .iter()
            .rposition(|e| normalized(e, false) == normalized(old, false))
    {
        entries.remove(index);
    }
    let append = add && !entries.iter().any(|e| normalized(e, expandable) == target);
    if append {
        entries.push(if directory.contains(';') {
            format!("\"{directory}\"")
        } else {
            directory.to_owned()
        });
    }
    let joined = entries.join(";");
    if joined.encode_utf16().count() >= 32767 {
        return Err(io::Error::other(
            "The updated user PATH exceeds the Windows environment variable limit",
        ));
    }
    let mut next = joined.to_reg_value();
    if expandable {
        next.vtype = REG_EXPAND_SZ;
    }
    let next = (!entries.is_empty()).then_some(next);
    if optional(environment.get_raw_value("Path"))? != original {
        return Err(io::Error::other(
            "The user PATH changed during setup. Retry the installation",
        ));
    }
    if next != original {
        write_path(&environment, next.as_ref())?;
    }
    let marker = if append {
        app.set_value(OWNER, &directory)
    } else {
        optional(app.delete_value(OWNER)).map(|_| ())
    };
    if let Err(e) = marker {
        if next != original && optional(environment.get_raw_value("Path"))? == next {
            write_path(&environment, original.as_ref())?;
        }
        return Err(e);
    }
    Ok(())
}
