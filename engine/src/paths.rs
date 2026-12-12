use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Overrides {
    pub data_dir: Option<PathBuf>,
    pub db: Option<PathBuf>,
    pub log: Option<PathBuf>,
    pub env: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub db: PathBuf,
    pub log: PathBuf,
    pub env_file: PathBuf,
}

pub fn resolve(o: &Overrides, getenv: &dyn Fn(&str) -> Option<OsString>, legacy_exists: &dyn Fn(&Path) -> bool) -> Paths {
    let var = |k: &str| getenv(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = getenv("HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let legacy = home.as_ref().map(|h| h.join(".tesla/telemetry"));
    let data_dir = o
        .data_dir
        .clone()
        .or_else(|| var("CONTACTOR_DATA_DIR"))
        .or_else(|| legacy.filter(|l| legacy_exists(&l.join("raw_telemetry.db"))))
        .or_else(|| home.map(|h| h.join(".contactor")))
        .unwrap_or_else(|| PathBuf::from("./data"));
    Paths {
        db: o.db.clone().or_else(|| var("CONTACTOR_DB")).or_else(|| var("SQLITE_DB_PATH")).unwrap_or_else(|| data_dir.join("raw_telemetry.db")),
        log: o.log.clone().or_else(|| var("CONTACTOR_LOG")).unwrap_or_else(|| data_dir.join("logs/server.log")),
        env_file: o.env.clone().or_else(|| var("CONTACTOR_ENV_FILE")).unwrap_or_else(|| data_dir.join(".env")),
        data_dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn data_dir_env_drives_every_default() {
        let p = resolve(&Overrides::default(), &env(&[("CONTACTOR_DATA_DIR", "/data")]), &|_| false);
        assert_eq!(p.db, PathBuf::from("/data/raw_telemetry.db"));
        assert_eq!(p.log, PathBuf::from("/data/logs/server.log"));
        assert_eq!(p.env_file, PathBuf::from("/data/.env"));
    }

    #[test]
    fn flags_beat_env_beat_defaults() {
        let o = Overrides { db: Some("/flag.db".into()), ..Default::default() };
        let p = resolve(&o, &env(&[("CONTACTOR_DATA_DIR", "/data"), ("CONTACTOR_DB", "/env.db")]), &|_| false);
        assert_eq!(p.db, PathBuf::from("/flag.db"));
        let p = resolve(&Overrides::default(), &env(&[("CONTACTOR_DATA_DIR", "/data"), ("SQLITE_DB_PATH", "/env.db")]), &|_| false);
        assert_eq!(p.db, PathBuf::from("/env.db"));
    }

    #[test]
    fn legacy_home_dir_only_when_nothing_explicit_and_db_exists() {
        let e = env(&[("HOME", "/h")]);
        assert_eq!(resolve(&Overrides::default(), &e, &|p| p == Path::new("/h/.tesla/telemetry/raw_telemetry.db")).data_dir, PathBuf::from("/h/.tesla/telemetry"));
        assert_eq!(resolve(&Overrides::default(), &e, &|_| false).data_dir, PathBuf::from("/h/.contactor"));
        assert_eq!(resolve(&Overrides::default(), &env(&[]), &|_| false).data_dir, PathBuf::from("./data"));
        let e = env(&[("HOME", "/h"), ("CONTACTOR_DATA_DIR", "/d")]);
        assert_eq!(resolve(&Overrides::default(), &e, &|_| true).data_dir, PathBuf::from("/d"));
    }
}
