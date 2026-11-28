use crate::inventory::{read, revision};
use anyhow::{Context as _, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn prepare(dir: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    Ok(())
}

fn parent(p: &Path) -> Result<&Path> {
    p.parent()
        .filter(|s| !s.as_os_str().is_empty())
        .ok_or_else(|| anyhow!("Expected an absolute file path"))
}

fn resolved(p: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(p) {
        Ok(_) => fs::canonicalize(p).context("Cannot resolve config file"),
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
        ensure!(
            meta.uid() == file.as_file().metadata()?.uid() && meta.nlink() == 1,
            "Cannot safely replace a file with different ownership or hard links"
        );
        if !private {
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777))?;
        }
    }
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
    let lock = File::open(dir)?;
    lock.lock()?;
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
        let path = resolved(&path)?;
        let data = read(&path)?;
        let settings = match &data {
            Some(text) => toml::from_str(text).map_err(|_| {
                anyhow!(
                    "Invalid ProjectQ settings. Check the TOML file at {}",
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
        let old_dir = parent(&self.path)?;
        let new_dir = parent(to)?;
        prepare(old_dir)?;
        prepare(new_dir)?;
        let new_path = new_dir.canonicalize()?.join(to.file_name().unwrap());
        if resolved(&self.path)? == new_path {
            return Ok(());
        }
        let old_lock = File::open(old_dir)?;
        old_lock.lock()?;
        ensure!(
            read(&self.path)?.as_deref().map(revision) == self.rev,
            "Settings changed. Reopen ProjectQ"
        );
        ensure!(
            fs::symlink_metadata(&new_path).is_err_and(|e| e.kind() == ErrorKind::NotFound),
            "Destination already exists"
        );
        let data = toml::to_string_pretty(&self.settings)?;
        let link_dir = tempfile::tempdir_in(old_dir)?;
        let link = link_dir.path().join("location");
        symlink(&new_path, &link)?;
        temp(&new_path, &data, true)?.persist_noclobber(&new_path)?;
        if let Err(e) = fs::rename(link, &self.path) {
            fs::remove_file(&new_path)?;
            return Err(e.into());
        }
        File::open(new_dir)?.sync_all()?;
        old_lock.sync_all()?;
        self.path = new_path;
        self.rev = Some(revision(&data));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let mut next = Store::open(old)?;
        assert_eq!(next.path, new);
        assert_eq!(next.settings.variables["key"], "example");
        assert_eq!(fs::metadata(&new)?.mode() & 0o777, 0o600);
        let busy = dir.path().join("busy");
        fs::write(&busy, "keep")?;
        assert!(next.relocate(&busy).is_err());
        assert_eq!(fs::read_to_string(busy)?, "keep");
        Ok(())
    }
}
