//! Keeping the volumes out of the uninstall's way, or removing them.

use std::fs;
use std::path::Path;

use zeatend_plan::uninstall::Volume;

use super::{at, io, metadata, remove_tree};
use crate::InstallError;

/// Checks both locations before stopping any node.
pub(super) fn inspect(
    root: &Path,
    volumes: &[Volume],
    delete_volumes: bool,
) -> Result<(Vec<&'static str>, bool), InstallError> {
    let mut present = Vec::new();
    let mut stashed = false;
    for volume in volumes {
        let path = at(root, volume.path);
        let in_place = metadata(&path)?.is_some();
        if let Some(stash) = volume.stash.map(|s| at(root, s))
            && metadata(&stash)?.is_some()
        {
            if in_place && !delete_volumes {
                return Err(InstallError::StashExists { path, stash });
            }
            stashed = true;
        } else if !in_place {
            continue;
        }
        present.push(volume.path);
    }
    Ok((present, stashed))
}

/// Moves the volumes that the uninstall would remove out of its way.
pub(super) fn stash(root: &Path, volumes: &[Volume]) -> Result<(), InstallError> {
    for volume in volumes {
        let Some(stash) = volume.stash else { continue };
        let (path, stash) = (at(root, volume.path), at(root, stash));
        if metadata(&path)?.is_none() {
            continue;
        }
        if metadata(&stash)?.is_some() {
            return Err(InstallError::StashExists { path, stash });
        }
        if let Err(source) = fs::rename(&path, &stash) {
            return Err(InstallError::Stash {
                path,
                stash,
                source,
            });
        }
    }
    Ok(())
}

/// Moves stashed volumes back to their place.
pub(super) fn restore(root: &Path, volumes: &[Volume]) -> Result<(), InstallError> {
    for volume in volumes {
        let Some(stash) = volume.stash else { continue };
        let (path, stash) = (at(root, volume.path), at(root, stash));
        if metadata(&stash)?.is_none() {
            continue;
        }
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io(dir))?;
        }
        if let Err(source) = fs::rename(&stash, &path) {
            return Err(InstallError::Restore {
                path,
                stash,
                source,
            });
        }
    }
    Ok(())
}

/// Removes the volumes, in their place and stashed.
pub(super) fn delete(root: &Path, volumes: &[Volume]) -> Result<(), InstallError> {
    for volume in volumes {
        for path in [Some(volume.path), volume.stash].into_iter().flatten() {
            remove_tree(&at(root, path))?;
        }
    }
    Ok(())
}
