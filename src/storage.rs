use crate::inventory::{read, revision};
use anyhow::{Context as _, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn dir_lock(dir: &Path) -> Result<File> {
    #[cfg(unix)]
    let f = File::open(dir)?;
    #[cfg(windows)]
    let f = {
        // Both generations must take the same lock when editing a native config.
        let path = std::env::temp_dir().join(format!(
            "projectq-{:016x}.lock",
            revision(&dunce::canonicalize(dir)?.to_string_lossy().to_lowercase())
        ));
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?
    };
    f.lock()?;
    Ok(f)
}
#[cfg(windows)]
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Locator {
    #[serde(alias = "projectq_settings_location")]
    settings_location: PathBuf,
}

pub fn default_settings_path(config_dir: &Path) -> Result<PathBuf> {
    let current = config_dir.join("repositor/settings.toml");
    let previous = config_dir.join("projectq/settings.toml");
    for path in [&current, &previous] {
        match fs::symlink_metadata(path) {
            Ok(_) => return Ok(path.clone()),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("Cannot inspect {}", path.display())),
        }
    }
    Ok(current)
}

fn settings_path(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        resolved(path)
    }
    #[cfg(windows)]
    {
        let mut cur = resolved(path)?;
        let mut seen = std::collections::HashSet::new();
        while let Some(data) = read(&cur)? {
            let Ok(l) = toml::from_str::<Locator>(&data) else {
                break;
            };
            ensure!(
                seen.insert(cur) && seen.len() <= 32 && l.settings_location.is_absolute(),
                "Invalid settings location chain"
            );
            cur = resolved(&l.settings_location)?;
        }
        Ok(cur)
    }
}
fn write_alias(target: &Path, dest: &Path) -> Result<()> {
    #[cfg(unix)]
    symlink(target, dest)?;
    #[cfg(windows)]
    fs::write(
        dest,
        toml::to_string(&Locator {
            settings_location: target.to_owned(),
        })?,
    )?;
    Ok(())
}
fn alias_target(path: &Path) -> Result<Option<PathBuf>> {
    #[cfg(unix)]
    {
        Ok(if fs::symlink_metadata(path)?.is_symlink() {
            Some(fs::read_link(path)?)
        } else {
            None
        })
    }
    #[cfg(windows)]
    {
        Ok(read(path)?
            .and_then(|s| toml::from_str::<Locator>(&s).ok())
            .map(|l| l.settings_location))
    }
}

fn prepare(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(dir)?;
    Ok(())
}

fn parent(p: &Path) -> Result<&Path> {
    p.parent()
        .filter(|s| !s.as_os_str().is_empty())
        .ok_or_else(|| anyhow!("Expected an absolute file path"))
}

fn resolved(p: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(p) {
        Ok(_) => dunce::canonicalize(p).context("Cannot resolve config file"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(p.to_path_buf()),
        Err(e) => Err(e.into()),
    }
}

fn temp(path: &Path, data: &str, private: bool) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(parent(path)?)?;
    if let Ok(meta) = fs::metadata(path) {
        ensure!(
            meta.is_file() && !meta.permissions().readonly(),
            "Config file is read-only"
        );
        #[cfg(unix)]
        ensure!(
            meta.uid() == file.as_file().metadata()?.uid() && meta.nlink() == 1,
            "Cannot safely replace a file with different ownership or hard links"
        );
        #[cfg(unix)]
        if !private {
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777))?;
        }
    }
    #[cfg(windows)]
    crate::windows::permissions(file.path(), path, private)?;
    file.write_all(data.as_bytes())?;
    file.as_file().sync_all()?;
    Ok(file)
}

// A directory lock serializes our atomic replacements without leaving sidecar files.
pub fn update(
    path: &Path,
    expected: Option<u64>,
    private: bool,
    edit: impl FnOnce(&str) -> Result<String>,
) -> Result<u64> {
    let path = resolved(path)?;
    let dir = parent(&path)?;
    prepare(dir)?;
    let lock = dir_lock(dir)?;
    ensure!(
        resolved(&path)? == path || !path.exists(),
        "File moved. Refresh first"
    );
    let old = read(&path)?;
    ensure!(
        old.as_deref().map(revision) == expected,
        "File changed since scan. Refresh and retry"
    );
    let data = edit(old.as_deref().unwrap_or_default())?;
    let file = temp(&path, &data, private)?;
    ensure!(
        read(&path)? == old,
        "File changed during edit. Refresh and retry"
    );
    if old.is_some() {
        file.persist(&path)?;
    } else {
        file.persist_noclobber(&path)?;
    }
    lock.sync_all()?;
    Ok(revision(&data))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub brand_icons: bool,
    pub variables: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            brand_icons: true,
            variables: BTreeMap::new(),
        }
    }
}

pub struct Store {
    pub path: PathBuf,
    pub settings: Settings,
    rev: Option<u64>,
}

impl Store {
    pub fn open(path: PathBuf) -> Result<Self> {
        let path = settings_path(&path)?;
        let data = read(&path)?;
        let settings = match &data {
            Some(text) => toml::from_str(text).map_err(|_| {
                anyhow!(
                    "Invalid Repositor settings. Check the TOML file at {}",
                    path.display()
                )
            })?,
            None => Settings::default(),
        };
        Ok(Self {
            path,
            settings,
            rev: data.as_deref().map(revision),
        })
    }

    pub fn save(&mut self, edit: impl FnOnce(&mut Settings)) -> Result<()> {
        let mut next = self.settings.clone();
        edit(&mut next);
        let data = toml::to_string_pretty(&next)?;
        self.path = settings_path(&self.path)?;
        self.rev = Some(update(&self.path, self.rev, true, |_| Ok(data))?);
        self.settings = next;
        Ok(())
    }

    pub fn relocate(&mut self, to: &Path) -> Result<()> {
        ensure!(to.is_absolute(), "Enter an absolute file path");
        ensure!(to.file_name().is_some(), "Enter a file name");
        if to == self.path {
            return Ok(());
        }
        let old_path = settings_path(&self.path)?;
        let old_dir = parent(&old_path)?;
        let new_dir = parent(to)?;
        prepare(old_dir)?;
        prepare(new_dir)?;
        let old_dir = dunce::canonicalize(old_dir)?;
        let new_dir = dunce::canonicalize(new_dir)?;
        let new_path = new_dir.join(to.file_name().unwrap());
        let old_path = old_dir.join(old_path.file_name().unwrap());
        if old_path == new_path {
            return Ok(());
        }
        // Acquire directory locks in a stable order for moves between filesystems.
        let mut dirs = vec![&old_dir, &new_dir];
        dirs.sort();
        dirs.dedup();
        let mut locks = Vec::new();
        for dir in dirs {
            let file = dir_lock(dir)?;
            locks.push(file);
        }
        ensure!(
            settings_path(&old_path)? == old_path
                && read(&old_path)?.as_deref().map(revision) == self.rev,
            "Settings changed. Reopen Repositor"
        );
        let alias = match fs::symlink_metadata(&new_path) {
            Ok(_) => {
                let alias = alias_target(&new_path)?;
                ensure!(
                    alias.is_some() && settings_path(&new_path)? == old_path,
                    "Destination already exists"
                );
                alias
            }
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let data = toml::to_string_pretty(&self.settings)?;
        let link_dir = tempfile::tempdir_in(&old_dir)?;
        let link = link_dir.path().join("location");
        write_alias(&new_path, &link)?;
        let file = temp(&new_path, &data, true)?;
        if alias.is_some() {
            file.persist(&new_path)?;
        } else {
            file.persist_noclobber(&new_path)?;
        }
        if let Err(e) = fs::rename(&link, &old_path) {
            if let Some(original) = alias {
                let back = tempfile::tempdir_in(&new_dir)?;
                let rollback = back.path().join("alias");
                write_alias(&original, &rollback)?;
                fs::rename(rollback, &new_path)?;
            } else {
                fs::remove_file(&new_path)?;
            }
            return Err(e.into());
        }
        for lock in locks {
            lock.sync_all()?;
        }
        self.path = new_path;
        self.rev = Some(revision(&data));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_preserves_existing_settings_and_prefers_the_new_default() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let current = dir.path().join("repositor/settings.toml");
        let previous = dir.path().join("projectq/settings.toml");
        assert_eq!(default_settings_path(dir.path())?, current);

        let mut store = Store::open(previous.clone())?;
        store.save(|settings| settings.brand_icons = false)?;
        assert_eq!(default_settings_path(dir.path())?, previous);
        let custom = dir.path().join("custom.toml");
        store.relocate(&custom)?;
        #[cfg(windows)]
        {
            let pointer = fs::read_to_string(&previous)?;
            assert!(pointer.starts_with("settings_location ="));
            fs::write(
                &previous,
                pointer.replacen("settings_location", "projectq_settings_location", 1),
            )?;
        }
        let reopened = Store::open(default_settings_path(dir.path())?)?;
        assert_eq!(reopened.path, custom);
        assert!(!reopened.settings.brand_icons);

        Store::open(current.clone())?.save(|settings| settings.brand_icons = true)?;
        assert_eq!(default_settings_path(dir.path())?, current);
        assert!(Store::open(current)?.settings.brand_icons);
        Ok(())
    }

    #[test]
    fn relocation_survives_restart_and_refuses_conflicts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let old = dir.path().join("app.toml");
        let new = dir.path().join("other/config.toml");
        let mut s = Store::open(old.clone())?;
        let mut stale = Store::open(old.clone())?;
        s.save(|s| {
            s.variables.insert("key".into(), "example".into());
        })?;
        assert!(stale.save(|s| s.brand_icons = true).is_err());
        s.relocate(&new)?;
        let mut next = Store::open(old.clone())?;
        assert_eq!(next.path, new);
        assert_eq!(next.settings.variables["key"], "example");
        #[cfg(unix)]
        assert_eq!(fs::metadata(&new)?.mode() & 0o777, 0o600);
        let busy = dir.path().join("busy");
        fs::write(&busy, "keep")?;
        assert!(next.relocate(&busy).is_err());
        assert_eq!(fs::read_to_string(busy)?, "keep");
        next.relocate(&old)?;
        assert!(fs::symlink_metadata(&old)?.is_file());
        assert_eq!(Store::open(new)?.path, old);
        Ok(())
    }
}
