use std::collections::VecDeque;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use async_fs as fs;
use mlua::prelude::*;

use super::options::FsWriteOptions;

pub struct CopyContents {
    // Vec<(relative depth, path)>
    pub dirs: Vec<(usize, PathBuf)>,
    pub files: Vec<(usize, PathBuf)>,
}

async fn get_contents_at(root: PathBuf) -> LuaResult<CopyContents> {
    blocking::unblock(move || -> std::io::Result<CopyContents> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();

        let mut queue = VecDeque::new();

        let normalized_root = std::fs::canonicalize(&root).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("Failed to canonicalize root directory path\n{e}"),
            )
        })?;

        // Push initial children of the root path into the queue
        for entry in std::fs::read_dir(&normalized_root)? {
            queue.push_back((1, entry?.path()));
        }

        // Go through the current queue, pushing to it
        // when we find any new descendant directories
        while let Some((current_depth, current_path)) = queue.pop_front() {
            // symlink_metadata, not metadata - metadata follows links and
            // would report the target's type, walking symlink cycles forever.
            let meta = std::fs::symlink_metadata(&current_path)?;
            if meta.is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    format!(
                        "Symlinks are not yet supported, encountered at path '{}'",
                        current_path.display()
                    ),
                ));
            } else if meta.is_dir() {
                for entry in std::fs::read_dir(&current_path)? {
                    queue.push_back((current_depth + 1, entry?.path()));
                }
                dirs.push((current_depth, current_path));
            } else {
                files.push((current_depth, current_path));
            }
        }

        // Ensure that all directory and file paths are relative to the root path
        // SAFETY: Since we only ever push dirs and files relative to the root, unwrap is safe
        for (_, dir) in &mut dirs {
            *dir = dir.strip_prefix(&normalized_root).unwrap().to_path_buf();
        }
        for (_, file) in &mut files {
            *file = file.strip_prefix(&normalized_root).unwrap().to_path_buf();
        }

        Ok(CopyContents { dirs, files })
    })
    .await
    .map_err(|e| LuaError::RuntimeError(e.to_string()))
}

async fn ensure_no_dir_exists(path: impl AsRef<Path>) -> LuaResult<()> {
    let path = path.as_ref();
    match fs::metadata(&path).await {
        Ok(meta) if meta.is_dir() => Err(LuaError::RuntimeError(format!(
            "A directory already exists at the path '{}'",
            path.display()
        ))),
        _ => Ok(()),
    }
}

async fn ensure_no_file_exists(path: impl AsRef<Path>) -> LuaResult<()> {
    let path = path.as_ref();
    match fs::metadata(&path).await {
        Ok(meta) if meta.is_file() => Err(LuaError::RuntimeError(format!(
            "A file already exists at the path '{}'",
            path.display()
        ))),
        _ => Ok(()),
    }
}

pub async fn copy(
    source: impl AsRef<Path>,
    target: impl AsRef<Path>,
    options: FsWriteOptions,
) -> LuaResult<()> {
    let source = source.as_ref();
    let target = target.as_ref();

    // Check if we got a file or directory - we will handle them differently below
    let (is_dir, is_file) = match fs::metadata(&source).await {
        Ok(meta) => (meta.is_dir(), meta.is_file()),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(LuaError::RuntimeError(format!(
                "No file or directory exists at the path '{}'",
                source.display()
            )));
        }
        Err(e) => return Err(e.into()),
    };
    if !is_file && !is_dir {
        return Err(LuaError::RuntimeError(format!(
            "The given path '{}' is not a file or a directory",
            source.display()
        )));
    }

    // Perform copying:
    //
    // 1. If we are not allowed to overwrite, make sure nothing exists at the target path
    // 2. If we are allowed to overwrite, remove any previous entry at the path
    // 3. Write all directories first
    // 4. Write all files

    if !options.overwrite {
        if is_file {
            ensure_no_file_exists(target).await?;
        } else if is_dir {
            ensure_no_dir_exists(target).await?;
        }
    }

    if is_file {
        fs::copy(source, target).await.map_err(|e| {
            LuaError::RuntimeError(format!(
                "Failed to copy '{}' to '{}': {e}",
                source.display(),
                target.display()
            ))
        })?;
    } else if is_dir {
        let contents = get_contents_at(source.to_path_buf()).await?;

        if options.overwrite {
            let (is_dir, is_file) = match fs::metadata(&target).await {
                Ok(meta) => (meta.is_dir(), meta.is_file()),
                Err(e) if e.kind() == ErrorKind::NotFound => (false, false),
                Err(e) => return Err(e.into()),
            };
            if is_dir {
                fs::remove_dir_all(target).await?;
            } else if is_file {
                fs::remove_file(target).await?;
            }
        }

        let source_root = source.to_path_buf();
        let target_root = target.to_path_buf();
        // One blocking round trip for the whole tree: doing this through the
        // async fs API dispatches once per directory and once per file.
        blocking::unblock(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&target_root).map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!("Failed to create directory '{}': {e}", target_root.display()),
                )
            })?;
            for (_, dir) in &contents.dirs {
                let path = target_root.join(dir);
                std::fs::create_dir_all(&path).map_err(|e| {
                    std::io::Error::new(
                        e.kind(),
                        format!("Failed to create directory '{}': {e}", path.display()),
                    )
                })?;
            }
            for (_, file) in &contents.files {
                let from = source_root.join(file);
                let to = target_root.join(file);
                std::fs::copy(&from, &to).map_err(|e| {
                    std::io::Error::new(
                        e.kind(),
                        format!("Failed to copy '{}' to '{}': {e}", from.display(), to.display()),
                    )
                })?;
            }
            Ok(())
        })
        .await
        .map_err(|e| LuaError::RuntimeError(e.to_string()))?;
    }

    Ok(())
}
