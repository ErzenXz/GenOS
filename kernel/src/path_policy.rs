//! Canonical bounded pathname policy shared by VFS and syscall validation.
//! This module has no mutable state, hardware access, or presentation effects.
//! Absolute paths use nonempty ASCII components; dot navigation and duplicate
//! separators are rejected instead of being interpreted differently by callers.
use crate::console_text::FixedText;
use genos_abi::{USER_PATH_MAX, USER_WRITABLE_PREFIX};

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= USER_PATH_MAX
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub fn valid_absolute_path(path: &str) -> bool {
    path.len() <= USER_PATH_MAX
        && (path == "/"
            || path
                .strip_prefix('/')
                .is_some_and(|rest| rest.split('/').all(valid_name)))
}

pub fn is_user_writable_path(path: &str) -> bool {
    valid_absolute_path(path)
        && path.len() > USER_WRITABLE_PREFIX.len()
        && path
            .get(..USER_WRITABLE_PREFIX.len())
            .is_some_and(|prefix| paths_equal(prefix, USER_WRITABLE_PREFIX))
}

pub fn is_user_writable_directory(path: &str) -> bool {
    paths_equal(path, USER_WRITABLE_PREFIX.trim_end_matches('/')) || is_user_writable_path(path)
}

/// Runtime authority includes boot-local files. GFS2 serialization must use
/// the narrower persistent predicate above.
pub fn mutable_file(path: &str) -> bool {
    is_user_writable_path(path) || crate::session_volume::owns(path)
}

pub fn mutable_directory(path: &str) -> bool {
    is_user_writable_directory(path)
        || paths_equal(path, crate::session_volume::ROOT)
        || crate::session_volume::owns(path)
}

pub fn paths_equal(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .all(|(left, right)| left.eq_ignore_ascii_case(&right))
}

pub fn join_child_path(parent: FixedText, name: FixedText) -> Option<FixedText> {
    let name = name.as_str();
    if !valid_absolute_path(parent.as_str()) || !valid_name(name) {
        return None;
    }
    let separator = if parent.as_str() == "/" { "" } else { "/" };
    let length = parent
        .len()
        .checked_add(separator.len())?
        .checked_add(name.len())?;
    if length > USER_PATH_MAX {
        return None;
    }
    let mut target = parent;
    target.push_str(separator);
    target.push_str(name);
    (target.len() == length).then_some(target)
}

/// Process-owned directory authority. Its root cannot be changed through a
/// pathname, and navigation at that root fails rather than silently clamping.
/// Paths remain canonical in the VFS; only this admission layer interprets dots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectoryScope {
    root: FixedText,
    current: FixedText,
}

impl DirectoryScope {
    pub fn new(root: FixedText) -> Option<Self> {
        valid_absolute_path(root.as_str()).then_some(Self {
            root,
            current: root,
        })
    }

    pub fn current(&self) -> FixedText {
        self.current
    }

    pub fn set_current(&mut self, path: FixedText) -> bool {
        if !valid_absolute_path(path.as_str()) || !self.contains(path.as_str()) {
            return false;
        }
        self.current = path;
        true
    }

    fn contains(&self, path: &str) -> bool {
        self.root.as_str() == "/"
            || paths_equal(path, self.root.as_str())
            || (path.len() > self.root.len()
                && path.as_bytes().get(self.root.len()) == Some(&b'/')
                && path
                    .get(..self.root.len())
                    .is_some_and(|prefix| paths_equal(prefix, self.root.as_str())))
    }

    /// The callback must consult the VFS before dispatch. Checking every parent
    /// also rejects `missing/../x` and `regular-file/../x`.
    pub fn resolve(
        &self,
        path: &str,
        mut is_directory: impl FnMut(&str) -> bool,
    ) -> Option<FixedText> {
        if path.is_empty() || path.len() > USER_PATH_MAX {
            return None;
        }
        let (mut current, rest) = if let Some(absolute_rest) = path.strip_prefix('/') {
            if !self.contains(path) {
                return None;
            }
            let rest = if self.root.as_str() == "/" {
                absolute_rest
            } else if paths_equal(path, self.root.as_str()) {
                ""
            } else {
                path.get(self.root.len() + 1..)?
            };
            (self.root, rest)
        } else {
            (self.current, path)
        };
        if rest.is_empty() {
            return Some(current);
        }
        for component in rest.split('/') {
            if !is_directory(current.as_str()) {
                return None;
            }
            match component {
                "." => {}
                ".." => {
                    if paths_equal(current.as_str(), self.root.as_str()) {
                        return None;
                    }
                    let slash = current.as_str().rfind('/')?;
                    current = FixedText::from_str(if slash == 0 {
                        "/"
                    } else {
                        &current.as_str()[..slash]
                    });
                }
                name if valid_name(name) => {
                    current = join_child_path(current, FixedText::from_str(name))?;
                }
                _ => return None,
            }
        }
        self.contains(current.as_str()).then_some(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_scope_resolves_relative_navigation_and_preserves_root() {
        let mut scope = DirectoryScope::new(FixedText::from_str("/USER")).unwrap();
        assert!(scope.set_current(FixedText::from_str("/USER/PROJECT")));
        for (input, expected) in [
            ("NOTE", "/USER/PROJECT/NOTE"),
            ("../NOTE", "/USER/NOTE"),
            ("./NOTE", "/USER/PROJECT/NOTE"),
            ("/user/NOTE", "/USER/NOTE"),
            ("..", "/USER"),
        ] {
            assert_eq!(scope.resolve(input, |_| true).unwrap().as_str(), expected);
        }
        for path in [
            "../../NOTE",
            "/USER/../TMP",
            "/USERLAND/NOTE",
            "/TMP/NOTE",
            "../..",
            "A//B",
            "A/",
            "",
            "A B",
        ] {
            assert!(scope.resolve(path, |_| true).is_none(), "{path}");
        }
        let before = scope;
        assert!(!scope.set_current(FixedText::from_str("/TMP")));
        assert!(!scope.set_current(FixedText::from_str("/USER/..")));
        assert_eq!(scope, before);
        assert!(DirectoryScope::new(FixedText::from_str("USER")).is_none());
    }

    #[test]
    fn directory_scope_requires_existing_directory_at_every_navigation_step() {
        let mut vfs = crate::vfs::RamVfs::new();
        vfs.init_root();
        vfs.mkdir("/USER").unwrap();
        vfs.mkdir("/USER/D").unwrap();
        vfs.touch("/USER/FILE").unwrap();
        let mut scope = DirectoryScope::new(FixedText::from_str("/")).unwrap();
        assert!(scope.set_current(FixedText::from_str("/USER/D")));
        for path in [
            "../FILE/../X",
            "../MISSING/../X",
            "/USER/FILE/.",
            "/../USER",
        ] {
            assert!(
                scope
                    .resolve(path, |path| vfs.find(path).is_some_and(
                        |node| node.kind() == crate::vfs::NodeKind::Directory
                    ))
                    .is_none(),
                "{path}"
            );
        }
        vfs.remove("/USER/D").unwrap();
        assert!(scope
            .resolve("../X", |path| vfs.find(path).is_some_and(|node| node
                .kind()
                == crate::vfs::NodeKind::Directory))
            .is_none());
    }

    #[test]
    fn directory_scope_checks_output_length_before_fixed_text_can_truncate() {
        let mut scope = DirectoryScope::new(FixedText::from_str("/")).unwrap();
        let at_limit = std::format!("/{}", "A".repeat(USER_PATH_MAX - 1));
        assert_eq!(
            scope.resolve(&at_limit, |_| true).unwrap().len(),
            USER_PATH_MAX
        );
        assert!(scope
            .resolve(&std::format!("{at_limit}A"), |_| true)
            .is_none());
        assert!(scope.set_current(FixedText::from_str(&at_limit)));
        assert!(scope.resolve("A", |_| true).is_none());
        assert_eq!(scope.resolve("../B", |_| true).unwrap().as_str(), "/B");
        assert_eq!(scope.current().as_str(), at_limit);
    }

    #[test]
    fn ambiguous_and_noncanonical_paths_are_rejected_before_authority() {
        for path in [
            "",
            "USER/A",
            "//USER/A",
            "/USER/",
            "/USER/./A",
            "/USER/../A",
            "/USER//A",
            "/USER/A B",
            "/USER/é",
            "/USER/..",
        ] {
            assert!(!valid_absolute_path(path), "{path}");
            assert!(!is_user_writable_path(path), "{path}");
        }
        for path in ["/", "/USER", "/user/.hidden", "/USER/A-B_1.TXT"] {
            assert!(valid_absolute_path(path));
        }
        assert!(!is_user_writable_path("/USERLAND/A"));
        assert!(!is_user_writable_path("/MEMORY.STATUS"));
        assert!(!is_user_writable_path("/USER"));
    }

    #[test]
    fn vfs_uses_the_same_creation_policy_without_partial_insertion() {
        let mut vfs = crate::vfs::RamVfs::new();
        vfs.init_root();
        vfs.mkdir("/USER").unwrap();
        let count = vfs.count();
        for path in ["/USER/..", "/USER/.", "/USER//X", "/USER/", "/USER/A B"] {
            assert_eq!(vfs.touch(path), Err(crate::vfs::VfsError::InvalidPath));
            assert_eq!(vfs.count(), count);
        }
        vfs.touch("/USER/GOOD.TXT").unwrap();
        assert!(vfs.find("/user/good.txt").is_some());
    }

    #[test]
    fn namespace_children_stay_beneath_the_owned_directory() {
        let parent = FixedText::from_str("/USER/PROJECTS");
        assert_eq!(
            join_child_path(parent, FixedText::from_str("GENOS"))
                .expect("valid child")
                .as_str(),
            "/USER/PROJECTS/GENOS"
        );
        assert!(join_child_path(parent, FixedText::from_str("..")).is_none());
        assert!(join_child_path(parent, FixedText::from_str("nested/name")).is_none());
        assert!(paths_equal("/USER/NOTE.TXT", "/user/note.txt"));
        assert!(is_user_writable_path("/user/note.txt"));
        assert!(is_user_writable_directory("/user"));
        assert!(join_child_path(
            FixedText::from_str("/USER/ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ABCDEFGHIJKLMNOPQRST"),
            FixedText::from_str("TOO-LONG")
        )
        .is_none());
    }
}
