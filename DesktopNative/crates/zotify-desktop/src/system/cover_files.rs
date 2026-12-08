//! Covers saved as files for the desktop's media controls, which show a cover from a file (a
//! server address would carry your sign-in). Kept in ~/.cache/zotify-desktop/covers; the newest
//! 50 stay (CoverFiles.kt).

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use zotify_core::data::api;
use zotify_core::data::credentials::Credentials;
use zotify_core::data::urls::{self, cover_size};
use zotify_core::dirs;
use zrt::rt::{self, Priority};

const KEEP: usize = 50;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub struct CoverFiles {
    agent: ureq::Agent,
    credentials: Rc<dyn Fn() -> Option<Credentials>>,
}

impl CoverFiles {
    pub fn new(agent: ureq::Agent, credentials: impl Fn() -> Option<Credentials> + 'static) -> Rc<CoverFiles> {
        Rc::new(CoverFiles { agent, credentials: Rc::new(credentials) })
    }

    /// The cover saved as a file (fetched first if needed), or None if it can't be had.
    pub async fn file(&self, cover_art_id: &str) -> Option<PathBuf> {
        let name: String = cover_art_id.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let credentials = (self.credentials)();
        let agent = self.agent.clone();
        let id = cover_art_id.to_string();
        rt::blocking(Priority::Background, move || {
            let directory = dirs::cache().join("covers");
            let file = directory.join(format!("{name}.jpg"));
            if fs::metadata(&file).map(|m| m.is_file() && m.len() > 0).unwrap_or(false) {
                if let Ok(f) = fs::File::options().append(true).open(&file) {
                    let _ = f.set_modified(SystemTime::now());
                }
                return Some(file);
            }
            let credentials = credentials?;
            if zotify_core::data::network::network_problem(&credentials.host()).is_some() {
                return None;
            }
            let _ = fs::create_dir_all(&directory);
            let signed = api::sign(&urls::cover_art(&id, cover_size::LARGE, None), &credentials)?;
            let mut response = agent.get(&signed).call().ok()?;
            let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().ok()?;
            if bytes.is_empty() {
                return None;
            }
            let temp = directory.join(format!("{name}.tmp"));
            fs::write(&temp, &bytes).ok()?;
            fs::rename(&temp, &file).ok()?;
            trim(&directory);
            Some(file)
        })
        .await
    }
}

fn trim(directory: &PathBuf) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jpg"))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect();
    if files.len() <= KEEP {
        return;
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    for (path, _) in files.into_iter().skip(KEEP) {
        let _ = fs::remove_file(path);
    }
}
