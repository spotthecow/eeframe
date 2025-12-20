use eframe::egui::{
    self, ColorImage,
    ahash::HashMap,
    load::{ImagePoll, LoadError},
    mutex::Mutex,
};
use log::error;
use once_cell::sync::Lazy;
use std::{mem::size_of, sync::Arc, task::Poll, thread};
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
}

impl S3Loader {
    pub const ID: &'static str = egui::generate_loader_id!(S3Loader);

    pub fn new(bucket: impl Into<String>, client: aws_sdk_s3::Client) -> Self {
        Self::with_fetcher(bucket, Arc::new(client))
    }

    pub fn with_fetcher(bucket: impl Into<String>, fetcher: Arc<dyn ObjectFetcher>) -> Self {
        Self {
            cache: Arc::new(Mutex::new(HashMap::default())),
            bucket: bucket.into(),
            fetcher,
        }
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

        let entry = self.cache.lock().get(&key).cloned();
        if let Some(entry) = entry {
            match entry {
                Poll::Ready(Ok(image)) => Ok(ImagePoll::Ready { image }),
                Poll::Ready(Err(err)) => Err(LoadError::Loading(err)),
                Poll::Pending => Ok(ImagePoll::Pending { size: None }),
            }
        } else {
            self.cache.lock().insert(key.clone(), Poll::Pending);

            thread::Builder::new()
                .name(format!("eeframe::loader::S3Loader::load({uri:?})"))
                .spawn({
                    let cache = self.cache.clone();
                    let bucket = self.bucket.clone();
                    let key = key.clone();
                    let fetcher = self.fetcher.clone();
                    let ctx = ctx.clone();
                    move || {
                        let result = fetcher.fetch_object(&bucket, &key).and_then(|bytes| {
                            egui_extras::image::load_image_bytes(&bytes)
                                .map(Arc::new)
                                .map_err(|err| err.to_string())
                        });

                        if let Err(ref err) = result {
                            error!("S3Loader failed for {bucket}/{key}: {err}");
                        }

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
            Ok(include_bytes!("../img/v.avif").to_vec())
        }
    }

    #[test]
    fn returns_id() {
        let loader = S3Loader::with_fetcher("bucket", Arc::new(StubFetcher));
        assert_eq!(loader.id(), "eeframe::loader::S3Loader");
    }

    #[test]
    fn rejects_unsupported_uri() {
        let loader = S3Loader::with_fetcher("bucket", Arc::new(StubFetcher));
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
