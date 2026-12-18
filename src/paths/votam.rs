//! `votam.conf`: moves ZapFast's folders (settings, both databases, caches,
//! the single-instance lock) somewhere other than the platform defaults.
//!
//! The file is looked for, first match wins:
//! 1. the path in the `VOTAM_CONF` environment variable (must exist);
//! 2. `votam.conf` next to the executable (portable copies);
//! 3. `votam.conf` in the platform's default config folder.
//!
//! No file means the platform defaults, as upstream. A file that cannot be
//! read or has an unknown key, a line without `=`, an empty value or a key
//! given twice is an error: ZapFast refuses to start rather than quietly
//! writing the databases somewhere the reader did not ask for.
//!
//! Format, one `key = value` per line; `#` or `;` starts a comment line:
//!
//! ```text
//! data_dir    = D:\ZapFast          # config, state, cache, run under it
//! state_dir   = D:\ZapFast\db       # archive.db and session.db live here
//! config_dir  = ...
//! cache_dir   = ...
//! runtime_dir = ...
//! migrate_from = C:\Users\me\AppData\Local\paolino\zapfast\data
//! ```
//!
//! `migrate_from` names the state folder the data was copied from. At start
//! each copied `archive.db` that has no key in the OS keyring yet takes the
//! key of the same account there: the key is filed under the folder's path,
//! so a copied archive cannot be opened without it. It moves no files.
//!
//! A `*_dir` key wins over `data_dir`. A relative path is taken from the
//! folder that holds `votam.conf`; `~` is the home folder. Values may be
//! wrapped in double quotes.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use super::AppDirs;

pub const FILE_NAME: &str = "votam.conf";
pub const ENV_VAR: &str = "VOTAM_CONF";

/// Paths `votam.conf` sets; `None` keeps the default.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub data_dir: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub runtime_dir: Option<PathBuf>,
    pub migrate_from: Option<PathBuf>,
}

impl Overrides {
    /// `defaults` with this file's paths put in.
    pub fn apply(self, defaults: AppDirs) -> AppDirs {
        let root = self.data_dir.map(|root| AppDirs::under(&root));
        let pick = |own: Option<PathBuf>, from_root: Option<PathBuf>, default: PathBuf| {
            own.or(from_root).unwrap_or(default)
        };
        AppDirs {
            config: pick(
                self.config_dir,
                root.as_ref().map(|r| r.config.clone()),
                defaults.config,
            ),
            state: pick(
                self.state_dir,
                root.as_ref().map(|r| r.state.clone()),
                defaults.state,
            ),
            cache: pick(
                self.cache_dir,
                root.as_ref().map(|r| r.cache.clone()),
                defaults.cache,
            ),
            runtime: pick(
                self.runtime_dir,
                root.as_ref().map(|r| r.runtime.clone()),
                defaults.runtime,
            ),
        }
    }
}

/// The `votam.conf` to read, if any: `env` (the `VOTAM_CONF` value), then
/// `exe_dir`, then `default_config`.
pub fn locate(
    env: Option<std::ffi::OsString>,
    exe_dir: Option<&Path>,
    default_config: &Path,
) -> std::io::Result<Option<PathBuf>> {
    if let Some(value) = env.filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        if !path.is_file() {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("{ENV_VAR} names {}, which is not a file", path.display()),
            ));
        }
        return Ok(Some(path));
    }
    for dir in exe_dir.into_iter().chain([default_config]) {
        let candidate = dir.join(FILE_NAME);
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Reads `path`. Relative values are taken from the file's folder.
pub fn load(path: &Path) -> std::io::Result<Overrides> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        Error::new(
            error.kind(),
            format!("could not read {}: {error}", path.display()),
        )
    })?;
    let base = path.parent().unwrap_or(Path::new("."));
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    parse(&text, base, home.as_deref()).map_err(|message| {
        Error::new(
            ErrorKind::InvalidData,
            format!("{}: {message}", path.display()),
        )
    })
}

/// Parses the file's text; errors name the line.
pub fn parse(text: &str, base: &Path, home: Option<&Path>) -> Result<Overrides, String> {
    let mut overrides = Overrides::default();
    // A UTF-8 byte order mark, as Notepad may write.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {number}: expected `key = value`"));
        };
        let key = key.trim();
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(value);
        if value.is_empty() {
            return Err(format!("line {number}: `{key}` has no value"));
        }
        let slot = match key {
            "data_dir" => &mut overrides.data_dir,
            "config_dir" => &mut overrides.config_dir,
            "state_dir" => &mut overrides.state_dir,
            "cache_dir" => &mut overrides.cache_dir,
            "runtime_dir" => &mut overrides.runtime_dir,
            "migrate_from" => &mut overrides.migrate_from,
            _ => {
                return Err(format!(
                    "line {number}: unknown key `{key}` (known: data_dir, config_dir, state_dir, cache_dir, runtime_dir, migrate_from)"
                ));
            }
        };
        if slot.is_some() {
            return Err(format!("line {number}: `{key}` is set twice"));
        }
        *slot = Some(
            resolve(value, base, home).map_err(|message| format!("line {number}: {message}"))?,
        );
    }
    Ok(overrides)
}

fn resolve(value: &str, base: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let path = if value == "~" || value.starts_with("~/") || value.starts_with("~\\") {
        let home = home.ok_or("`~` used, but the home folder is unknown")?;
        match value.get(2..) {
            Some(rest) if !rest.is_empty() => home.join(rest),
            _ => home.to_path_buf(),
        }
    } else {
        PathBuf::from(value)
    };
    Ok(if path.is_relative() {
        base.join(path)
    } else {
        path
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> AppDirs {
        AppDirs {
            config: "/default/config".into(),
            state: "/default/state".into(),
            cache: "/default/cache".into(),
            runtime: "/default/run".into(),
        }
    }

    fn abs(name: &str) -> PathBuf {
        // An absolute path on every platform the tests run on.
        std::env::temp_dir().join(name)
    }

    #[test]
    fn data_dir_moves_every_folder_and_a_specific_key_wins() {
        // The point of the file: one line moves both databases with the rest,
        // and a *_dir line can still put one folder elsewhere.
        let root = abs("votam-root");
        let db = abs("votam-db");
        let text = format!(
            "# comment\n; also a comment\n\ndata_dir = {}\nstate_dir = \"{}\"\n",
            root.display(),
            db.display()
        );
        let dirs = parse(&text, Path::new("/conf"), None)
            .unwrap()
            .apply(defaults());
        assert_eq!(dirs.config, root.join("config"));
        assert_eq!(dirs.cache, root.join("cache"));
        assert_eq!(dirs.runtime, root.join("run"));
        assert_eq!(dirs.state, db);
    }

    #[test]
    fn migrate_from_is_read_and_moves_no_folder() {
        // It only says where the copy came from; the folders still follow
        // data_dir and the *_dir keys.
        let old = abs("old-state");
        let text = format!("migrate_from = {}\n", old.display());
        let parsed = parse(&text, Path::new("/conf"), None).unwrap();
        assert_eq!(parsed.migrate_from, Some(old));
        let dirs = parsed.apply(defaults());
        assert_eq!(dirs.state, PathBuf::from("/default/state"));
    }

    #[test]
    fn no_keys_keep_the_platform_defaults() {
        // An empty or comment-only file must not change where data lives.
        let dirs = parse("# nothing\n", Path::new("/conf"), None)
            .unwrap()
            .apply(defaults());
        assert_eq!(dirs.state, PathBuf::from("/default/state"));
        assert_eq!(dirs.config, PathBuf::from("/default/config"));
    }

    #[test]
    fn relative_paths_follow_the_file_and_tilde_is_home() {
        // A portable copy names `data` and means the folder beside the exe,
        // not whatever the current directory happens to be at launch.
        let base = abs("portable");
        let home = abs("home");
        let parsed = parse(
            "data_dir = data\ncache_dir = ~/zf-cache\n",
            &base,
            Some(&home),
        )
        .unwrap();
        assert_eq!(parsed.data_dir, Some(base.join("data")));
        assert_eq!(parsed.cache_dir, Some(home.join("zf-cache")));
    }

    #[test]
    fn mistakes_fail_loud_with_the_line_number() {
        // A typo must stop the start, never send the databases to the default
        // folder while the reader believes they are elsewhere.
        let base = Path::new("/conf");
        for (text, expected) in [
            ("stat_dir = /x\n", "line 1: unknown key"),
            ("# ok\nstate_dir /x\n", "line 2: expected"),
            ("state_dir =\n", "line 1: `state_dir` has no value"),
            (
                "state_dir = /a\nstate_dir = /b\n",
                "line 2: `state_dir` is set twice",
            ),
            ("cache_dir = ~/x\n", "home folder is unknown"),
        ] {
            let error = parse(text, base, None).unwrap_err();
            assert!(error.contains(expected), "{text:?} gave {error:?}");
        }
    }

    #[test]
    fn notepad_byte_order_mark_is_ignored() {
        let dir = abs("bom");
        let text = format!("\u{feff}state_dir = {}\n", dir.display());
        assert_eq!(
            parse(&text, Path::new("/conf"), None).unwrap().state_dir,
            Some(dir)
        );
    }

    #[test]
    fn lookup_order_is_env_then_exe_folder_then_config_folder() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("exe");
        let config = root.path().join("config");
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(locate(None, Some(&exe), &config).unwrap(), None);

        std::fs::write(config.join(FILE_NAME), "").unwrap();
        assert_eq!(
            locate(None, Some(&exe), &config).unwrap(),
            Some(config.join(FILE_NAME))
        );

        std::fs::write(exe.join(FILE_NAME), "").unwrap();
        assert_eq!(
            locate(None, Some(&exe), &config).unwrap(),
            Some(exe.join(FILE_NAME))
        );

        let named = root.path().join("elsewhere.conf");
        std::fs::write(&named, "").unwrap();
        assert_eq!(
            locate(Some(named.clone().into()), Some(&exe), &config).unwrap(),
            Some(named)
        );
        // An empty variable counts as unset.
        assert_eq!(
            locate(Some("".into()), Some(&exe), &config).unwrap(),
            Some(exe.join(FILE_NAME))
        );
    }

    #[test]
    fn env_naming_a_missing_file_is_an_error() {
        // Setting VOTAM_CONF is an explicit request; ignoring a wrong path
        // would silently fall back to another file or the defaults.
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing.conf");
        let error = locate(Some(missing.into()), None, root.path()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);
    }
}
