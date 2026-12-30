//! Reaching destinations (S3, FTP/SFTP, WebDAV, Google Drive, …) for Backup and the
//! Archive viewer, which also opens the archives earlier versions made on a destination.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{bail, Context as _, Result};
use captare_core::config::{Config, Secrets, UploadSettings};
use captare_core::history::RemoteArchive;
use captare_upload::browse::{self, RemoteEntry};
use captare_upload::{Registry, UploadContext};

use crate::trail::ms;

/// What a remote job needs, cloned from the app state.
pub struct Env {
    pub registry: std::sync::Arc<Registry>,
    pub config: Config,
    pub secrets: Secrets,
}

impl Env {
    fn settings(&self) -> UploadSettings {
        // A backup keeps its own name on the destination.
        UploadSettings { random_file_name: false, ..self.config.upload.clone() }
    }

    pub(crate) fn with<R>(&self, id: &str, options: Option<&toml::Table>, cancel: &AtomicBool, f: impl FnOnce(&Registry, &UploadContext) -> R) -> R {
        let own = self.config.uploader_options(id);
        let settings = self.settings();
        let progress = |_: u64, _: u64| {};
        let ctx = UploadContext { options: options.unwrap_or(&own), secrets: &self.secrets, settings: &settings, progress: &progress, cancel, interact: None };
        f(&self.registry, &ctx)
    }

    /// The destination's name for display.
    pub fn name(&self, id: &str) -> String {
        self.registry.get(id).map(|u| u.name()).unwrap_or_else(|| id.to_string())
    }

    /// Download an archive kept on a destination to `dest`.
    pub fn download(&self, r: &RemoteArchive, dest: &Path) -> Result<()> {
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        self.with(&r.dest, None, &cancel, |reg, ctx| browse::download(reg, &r.dest, ctx, &r.path, dest))?;
        log::debug!("archive on {} downloaded to {} in {} ms", r.dest, dest.display(), ms(t));
        Ok(())
    }
}

/// The service of a destination: an extra account (`ftp@Work`) works like its service.
fn service(id: &str) -> &str {
    id.rsplit_once('@').map(|(b, _)| b).filter(|b| browse::supports_browse(b)).unwrap_or(id)
}

/// The option with the folder Captare uploads to.
fn folder_option(id: &str) -> &'static str {
    match service(id) {
        "ftp" => "subfolder",
        "google_drive" => "folder_id",
        _ => "path",
    }
}

/// The folder Captare uploads to on `id` (the fixed part of its folder option), where the
/// walk starts. `""` is the destination's root.
pub(crate) fn start_folder(id: &str, options: &toml::Table) -> String {
    let v = options.get(folder_option(id)).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if service(id) == "google_drive" {
        return v;
    }
    // Folder templates (`shots/%y/%mo`) start walking at their fixed part.
    let fixed = match v.find('%') {
        Some(i) => v[..i].rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default(),
        None => v,
    };
    fixed.trim_matches('/').to_string()
}

/// Read `up` back from destination `id` and compare it with `local`, byte for byte.
pub fn same_there(env: &Env, id: &str, up: &RemoteEntry, local: &Path, work: &Path, cancel: &AtomicBool) -> Result<()> {
    use captare_tools::hash::{hash_file, Algorithm::Blake3};
    let back = work.join("check.tmp");
    let same = (|| {
        env.with(id, None, cancel, |reg, ctx| browse::download(reg, id, ctx, &up.path, &back)).with_context(|| format!("reading {} back", up.name))?;
        Ok(hash_file(Blake3, &back, &|_, _| {}, cancel)? == hash_file(Blake3, local, &|_, _| {}, cancel)?)
    })();
    let _ = std::fs::remove_file(&back);
    match same {
        Ok(true) => Ok(()),
        Ok(false) => bail!("{} arrived damaged", up.name),
        Err(e) => Err(e),
    }
}

/// The archive on this computer: itself, or a private copy downloaded once per session
/// from its destination.
pub fn local_copy(archive: &Path, remote: Option<&RemoteArchive>, env: &Env) -> anyhow::Result<PathBuf> {
    let Some(r) = remote else { return Ok(archive.to_path_buf()) };
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        r.hash(&mut h);
        format!("{:016x}", h.finish())
    };
    let dir = crate::archiving::scratch_dir().join("remote").join(key);
    captare_core::fsutil::ensure_private_dir(&dir)?;
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".into());
    let path = dir.join(captare_core::fsutil::sanitize_file_name(&name));
    // One download at a time: two files of the same archive would both write it.
    static DOWNLOAD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = DOWNLOAD.lock().unwrap_or_else(|e| e.into_inner());
    if !path.is_file() {
        let tmp = dir.join(".download.partial");
        env.download(r, &tmp)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    use captare_core::config::{ArchiveFormat, ArchiveLevel};
    use captare_core::history::{ArchivedFile, EntryKind, History};
    use captare_tools::archive::{self, Group, Lock, Member, Options, Unlock};
    use std::time::SystemTime;

    /// A shared folder as the destination.
    fn shared_folder(share: &Path) -> Env {
        let mut config = Config::default();
        let mut o = toml::Table::new();
        o.insert("directory".into(), toml::Value::String(share.to_str().unwrap().into()));
        config.uploaders.insert("shared_folder".into(), o);
        Env { registry: std::sync::Arc::new(Registry::new(vec![])), config, secrets: Secrets::default() }
    }

    /// Captare 0.1.48 and before could pack uploaded files into an archive on their
    /// destination: History records it there, and its files still come out.
    #[test]
    fn an_archive_made_on_a_destination_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let (share, out) = (dir.path().join("share"), dir.path().join("out"));
        std::fs::create_dir_all(&out).unwrap();
        let shot = dir.path().join("a.png");
        std::fs::write(&shot, b"first").unwrap();
        let members = vec![Member { path: shot, name: "a.png".into(), size: 5, modified: SystemTime::now(), may_go: false }];
        let opts = Options { format: ArchiveFormat::Zip, level: ArchiveLevel::Fast, lock: Lock::None };
        let made = archive::make(&Group { dir: out, stem: "2020-01".into(), members, folder: None }, &opts, &AtomicBool::new(false)).unwrap();
        // A folder of this run's own: the downloaded copy is kept by destination, path and size.
        let folder = dir.path().file_name().unwrap().to_str().unwrap();
        let path = format!("{folder}/2020-01.zip");
        std::fs::create_dir_all(share.join(folder)).unwrap();
        std::fs::copy(&made.path, share.join(&path)).unwrap();
        let history = History::open_in_memory().unwrap();
        let row = ArchivedFile {
            id: 0,
            archive: PathBuf::from(format!("shared_folder:/{path}")),
            member: "a.png".into(),
            kind: EntryKind::Image,
            size: 5,
            modified: chrono::Local::now(),
            history_id: None,
            remote: Some(RemoteArchive { dest: "shared_folder".into(), path, size: Some(made.size) }),
        };
        history.add_archived(&[row]).unwrap();
        let f = history.archived_files(None).unwrap().remove(0);
        let local = local_copy(&f.archive, f.remote.as_ref(), &shared_folder(&share)).unwrap();
        let open = dir.path().join("open");
        std::fs::create_dir_all(&open).unwrap();
        let taken = archive::extract(&local, &f.member, &Unlock::default(), &dir.path().join("scratch"), &open);
        let _ = std::fs::remove_dir_all(local.parent().unwrap());
        assert_eq!(std::fs::read(taken.unwrap()).unwrap(), b"first");
    }

    /// Older backups go only when what arrived is the new one, byte for byte.
    #[test]
    fn an_archive_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let env = shared_folder(&dir.path().join("share"));
        std::fs::create_dir_all(dir.path().join("share")).unwrap();
        let made = dir.path().join("made.zip");
        std::fs::write(&made, b"12345").unwrap();
        let cancel = AtomicBool::new(false);
        let up = RemoteEntry { name: "a.zip".into(), path: "a.zip".into(), is_dir: false, size: None, modified: None, public_url: None };
        for (there, ok) in [(Some(b"12345"), true), (Some(b"12346"), false), (None, false)] {
            let _ = std::fs::remove_file(dir.path().join("share/a.zip"));
            if let Some(b) = there {
                std::fs::write(dir.path().join("share/a.zip"), b).unwrap();
            }
            let r = same_there(&env, "shared_folder", &up, &made, dir.path(), &cancel);
            assert_eq!(r.is_ok(), ok, "{r:?}");
            assert!(!dir.path().join("check.tmp").exists());
        }
    }

    #[test]
    fn start_folder_takes_the_fixed_part() {
        let t = |id: &str, k: &str, v: &str| {
            let mut o = toml::Table::new();
            o.insert(k.into(), toml::Value::String(v.into()));
            start_folder(id, &o)
        };
        assert_eq!(t("s3", "path", "shots/%y/%mo/"), "shots");
        assert_eq!(t("s3", "path", "%y"), "");
        assert_eq!(t("ftp", "subfolder", "/pub/caps/"), "pub/caps");
        assert_eq!(t("google_drive", "folder_id", "1AbC"), "1AbC");
        assert_eq!(start_folder("webdav", &toml::Table::new()), "");
        assert_eq!(t("ftp@Work", "subfolder", "/work/%y"), "work");
        assert_eq!(t("google_drive@Home", "folder_id", "1XyZ"), "1XyZ");
    }
}
