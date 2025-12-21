use eframe::egui::{
    self, ColorImage,
    ahash::HashMap,
    load::{ImagePoll, LoadError},
    mutex::Mutex,
};
use log::*;
use once_cell::sync::Lazy;
use sha2::{Digest, Sha256};
use std::{fs, io, mem::size_of, path::PathBuf, sync::Arc, task::Poll, thread};
use tokio::runtime::{Builder, Runtime};

use crate::manifest::Manifest;

static TOKIO: Lazy<Runtime> = Lazy::new(|| {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("create shared tokio runtime")
});

pub fn runtime() -> &'static tokio::runtime::Runtime {
    &TOKIO
}

type Entry = Poll<Result<Arc<ColorImage>, String>>;

pub trait ObjectFetcher: Send + Sync + 'static {
    fn fetch_object(&self, bucket: &str, key: &str) -> Result<Vec<u8>, String>;
}

impl ObjectFetcher for aws_sdk_s3::Client {
    fn fetch_object(&self, bucket: &str, key: &str) -> Result<Vec<u8>, String> {
        TOKIO.block_on(async move {
            let response = self
                .get_object()
                .bucket(bucket)
                .key(key)
                .send()
                .await
                .map_err(|err| err.to_string())?;

            let bytes = response
                .body
                .collect()
                .await
                .map_err(|err| err.to_string())?
                .into_bytes()
                .to_vec();

            Ok(bytes)
        })
    }
}

pub struct S3Loader {
    cache: Arc<Mutex<HashMap<String, Entry>>>,
    bucket: String,
    fetcher: Arc<dyn ObjectFetcher>,
    cache_dir: PathBuf,
}

impl S3Loader {
    pub const ID: &'static str = egui::generate_loader_id!(S3Loader);

    pub fn new(
        bucket: impl Into<String>,
        client: aws_sdk_s3::Client,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        Self::with_fetcher(bucket, Arc::new(client), cache_dir)
    }

    pub fn with_fetcher(
        bucket: impl Into<String>,
        fetcher: Arc<dyn ObjectFetcher>,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        let cache_dir = cache_dir.into().join("eeframe");
        Self {
            cache: Arc::new(Mutex::new(HashMap::default())),
            bucket: bucket.into(),
            fetcher,
            cache_dir,
        }
    }

    fn key_path(cache_dir: impl Into<PathBuf>, key: &str) -> PathBuf {
        let cache_dir = cache_dir.into();
        let mut hasher = Sha256::new();
        hasher.update(key.as_bytes());
        let hex = hex::encode(hasher.finalize());
        cache_dir.join(hex)
    }

    fn read_cached(cache_dir: impl Into<PathBuf>, key: &str) -> io::Result<Vec<u8>> {
        fs::read(Self::key_path(cache_dir, key))
    }

    fn write_cached(cache_dir: impl Into<PathBuf>, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = Self::key_path(cache_dir, key);

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn fetch_manifest(&self) -> Result<Manifest, String> {
        let bytes = self.fetcher.fetch_object(&self.bucket, "manifest.json")?;
        serde_json::from_slice(&bytes).map_err(|err| format!("serde_json error: {err}"))
    }

    fn resolve_key(&self, uri: &str) -> Result<String, LoadError> {
        if let Some(key) = uri.strip_prefix("s3://") {
            Ok(key.to_owned())
        } else {
            Err(LoadError::NotSupported)
        }
    }
}

impl egui::load::ImageLoader for S3Loader {
    fn id(&self) -> &str {
        Self::ID
    }

    fn load(
        &self,
        ctx: &egui::Context,
        uri: &str,
        _size_hint: egui::SizeHint,
    ) -> egui::load::ImageLoadResult {
        let key = self.resolve_key(uri)?;

        // check memory cache
        if let Some(entry) = self.cache.lock().get(&key).cloned() {
            return match entry {
                Poll::Ready(Ok(image)) => {
                    debug!("{key} is ready");
                    Ok(ImagePoll::Ready { image })
                }
                Poll::Ready(Err(err)) => {
                    error!("error loading {key}: {err}");
                    Err(LoadError::Loading(err))
                }
                Poll::Pending => {
                    debug!("{key} is in flight");
                    Ok(ImagePoll::Pending { size: None })
                }
            };
        }

        // otherwise check disk cache
        let cache_dir = self.cache_dir.clone();
        if let Ok(bytes) = Self::read_cached(cache_dir, &key) {
            debug!("found {key} in disk cache");
            let result = egui_extras::image::load_image_bytes(&bytes).map(Arc::new);
            self.cache.lock().insert(
                key.clone(),
                Poll::Ready(result.clone().map_err(|err| err.to_string())),
            );
            return result.map(|image| ImagePoll::Ready { image });
        }

        // otherwise mark pending and start fetch
        debug!("{key} not found in cache. fetching.");
        self.cache.lock().insert(key.clone(), Poll::Pending);
        thread::Builder::new()
            .name(format!("S3Loader::load({key})"))
            .spawn({
                let cache = self.cache.clone();
                let bucket = self.bucket.clone();
                let fetcher = self.fetcher.clone();
                let ctx = ctx.clone();
                let cache_dir = self.cache_dir.clone();
                move || {
                    let result = fetcher.fetch_object(&bucket, &key).and_then(|bytes| {
                        // write to disk
                        if let Err(err) = Self::write_cached(cache_dir, &key, &bytes) {
                            return Err(err.to_string());
                        }
                        egui_extras::image::load_image_bytes(&bytes)
                            .map(Arc::new)
                            .map_err(|err| err.to_string())
                    });

                    let repaint = {
                        let mut cache = cache.lock();
                        if let std::collections::hash_map::Entry::Occupied(mut entry) =
                            cache.entry(key.clone())
                        {
                            *entry.get_mut() = Poll::Ready(result);
                            true
                        } else {
                            false
                        }
                    };
                    if repaint {
                        ctx.request_repaint();
                    }
                }
            })
            .map_err(|err| LoadError::Loading(err.to_string()))?;

        Ok(ImagePoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        if let Ok(key) = self.resolve_key(uri) {
            let _ = self.cache.lock().remove(&key);
        }
    }

    fn forget_all(&self) {
        self.cache.lock().clear();
    }

    fn byte_size(&self) -> usize {
        self.cache
            .lock()
            .values()
            .map(|result| match result {
                Poll::Ready(Ok(image)) => image.pixels.len() * size_of::<egui::Color32>(),
                Poll::Ready(Err(err)) => err.len(),
                Poll::Pending => 0,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::loader::{ObjectFetcher, S3Loader};
    use eframe::egui::load::{ImageLoader, LoadError};

    struct StubFetcher;

    impl ObjectFetcher for StubFetcher {
        fn fetch_object(&self, _bucket: &str, _key: &str) -> Result<Vec<u8>, String> {
            Ok(vec![b'o', b'k'])
        }
    }

    #[test]
    fn returns_id() {
        let cache_dir = dirs::cache_dir().unwrap();
        let loader = S3Loader::with_fetcher("bucket", Arc::new(StubFetcher), cache_dir);
        assert_eq!(loader.id(), "eeframe::loader::S3Loader");
    }

    #[test]
    fn rejects_unsupported_uri() {
        let cache_dir = dirs::cache_dir().unwrap();
        let loader = S3Loader::with_fetcher("bucket", Arc::new(StubFetcher), cache_dir);
        let ctx = eframe::egui::Context::default();

        let result = loader.load(
            &ctx,
            "http://example.com",
            eframe::egui::SizeHint::default(),
        );
        assert!(matches!(result, Err(LoadError::NotSupported)));

        let result = loader.load(&ctx, "not/supported", eframe::egui::SizeHint::default());
        assert!(matches!(result, Err(LoadError::NotSupported)));
    }
}
