use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

use crate::features::job_processor::app::ports::PortError;

const NAME_BYTES: usize = 32;

/// Images that Instagram has to download from us. Names are random, so only
/// someone we gave the link to can find a file.
pub struct MediaStore {
    dir: PathBuf,
}

impl MediaStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Returns the file name, to be served as `/media/{name}`.
    pub async fn save(&self, jpeg: &[u8]) -> Result<String, PortError> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let random: [u8; NAME_BYTES] = rand::random();
        let name = random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            + ".jpg";
        tokio::fs::write(self.dir.join(&name), jpeg).await?;
        Ok(name)
    }

    /// Deletes images older than `max_age` and returns how many. Other files are left alone.
    pub async fn prune(&self, max_age: Duration) -> Result<usize, PortError> {
        let mut entries = match tokio::fs::read_dir(&self.dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let now = SystemTime::now();
        let mut deleted = 0;
        while let Some(entry) = entries.next_entry().await? {
            if !entry.file_name().to_str().is_some_and(is_media_name) {
                continue;
            }
            let modified = entry.metadata().await?.modified()?;
            if now.duration_since(modified).unwrap_or_default() >= max_age {
                tokio::fs::remove_file(entry.path()).await?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

/// Exactly the names `save` makes, so a request can never point outside the folder.
fn is_media_name(name: &str) -> bool {
    name.strip_suffix(".jpg").is_some_and(|stem| {
        stem.len() == NAME_BYTES * 2 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub fn router(store: Arc<MediaStore>) -> Router {
    Router::new()
        .route("/media/{file}", get(serve))
        .with_state(store)
}

async fn serve(State(store): State<Arc<MediaStore>>, Path(file): Path<String>) -> Response {
    if !is_media_name(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(store.dir.join(&file)).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn start(store: Arc<MediaStore>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(store)).await });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn serves_saved_images() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MediaStore::new(dir.path().join("media")));
        let first = store.save(b"one").await.unwrap();
        let second = store.save(b"two").await.unwrap();
        assert_ne!(first, second);

        let base = start(store).await;
        let response = reqwest::get(format!("{base}/media/{first}")).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/jpeg");
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"one");
    }

    #[tokio::test]
    async fn never_serves_anything_else() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("secret.txt"), "secret").unwrap();
        std::fs::create_dir(dir.path().join("media")).unwrap();
        std::fs::write(dir.path().join("media/other.jpg"), "other").unwrap();
        let base = start(Arc::new(MediaStore::new(dir.path().join("media")))).await;

        let unknown = format!("{}.jpg", "a".repeat(64));
        for path in [
            "..%2Fsecret.txt",
            "%2e%2e%2fsecret.txt",
            "..%5Csecret.txt",
            "%2Fetc%2Fpasswd",
            "other.jpg",
            unknown.as_str(),
        ] {
            let response = reqwest::get(format!("{base}/media/{path}")).await.unwrap();
            assert_eq!(response.status(), 404, "{path}");
        }
        for name in [
            "../secret.txt".to_string(),
            format!("../{}.jpg", "a".repeat(61)),
            format!("{}.JPG", "a".repeat(64)),
            format!("{}.jpg", "A".repeat(64)),
        ] {
            assert!(!is_media_name(&name), "{name}");
        }
    }

    #[tokio::test]
    async fn prune_deletes_only_old_images() {
        let dir = tempfile::tempdir().unwrap();
        let store = MediaStore::new(dir.path().to_path_buf());
        std::fs::write(dir.path().join("keep.txt"), "x").unwrap();
        store.save(b"one").await.unwrap();

        assert_eq!(store.prune(Duration::from_secs(60)).await.unwrap(), 0);
        assert_eq!(store.prune(Duration::ZERO).await.unwrap(), 1);
        assert!(dir.path().join("keep.txt").exists());

        let missing = MediaStore::new(dir.path().join("missing"));
        assert_eq!(missing.prune(Duration::ZERO).await.unwrap(), 0);
    }
}
