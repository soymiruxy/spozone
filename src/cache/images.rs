use crate::config::cache_dir;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use image::ImageFormat;
use image::imageops::FilterType;
use lru::LruCache;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;
use tokio::sync::{Mutex, Semaphore};

const MAX_RAM_TEXTURES: usize = 18;
const MAX_CONCURRENT_LOADS: usize = 3;
const MAX_DISK_CACHE_BYTES: u64 = 120 * 1024 * 1024;

#[derive(Clone)]
struct DecodedRgb {
    width: u32,
    height: u32,
    bytes: glib::Bytes,
}

type WaiterMap = HashMap<String, Vec<async_channel::Sender<Option<DecodedRgb>>>>;

#[derive(Clone)]
pub struct ImageCache {
    library: Arc<super::db::LibraryDb>,
    textures: Rc<RefCell<LruCache<String, gdk::Texture>>>,
    http: reqwest::Client,
    runtime: tokio::runtime::Handle,
    sem: Arc<Semaphore>,
    in_flight: Arc<Mutex<WaiterMap>>,
}

impl ImageCache {
    pub fn new(
        http: reqwest::Client,
        runtime: tokio::runtime::Handle,
        library: Arc<super::db::LibraryDb>,
    ) -> Self {
        let cap = NonZeroUsize::new(MAX_RAM_TEXTURES).unwrap();
        runtime.spawn_blocking(prune_disk_cache);
        Self {
            library,
            textures: Rc::new(RefCell::new(LruCache::new(cap))),
            http,
            runtime,
            sem: Arc::new(Semaphore::new(MAX_CONCURRENT_LOADS)),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn prepare_art(
        &self,
        source: ArtSource,
    ) -> tokio::task::JoinHandle<Result<Vec<u8>, String>> {
        let http = self.http.clone();
        let sem = self.sem.clone();
        self.runtime.spawn(async move {
            let _permit = sem.acquire().await.map_err(|e| e.to_string())?;
            let paths = match source {
                ArtSource::File(path) => vec![path],
                ArtSource::Covers(urls) => {
                    let mut paths = Vec::new();
                    for url in urls {
                        let path = [512, 256, 192, 160, 128, 96, 88, 64]
                            .into_iter()
                            .map(|px| Self::disk_path(&url, px))
                            .find(|p| p.is_file());
                        let path = match path {
                            Some(path) => path,
                            None => ensure_cover_file(&http, &url, 256).await.ok_or(
                                "No se pudo cargar una portada. Elige otra o vuelve a intentarlo.",
                            )?,
                        };
                        paths.push(path);
                    }
                    paths
                }
            };
            tokio::task::spawn_blocking(move || compose_art(&paths))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    pub fn clear_ram(&self) {
        self.textures.borrow_mut().clear();
    }

    pub fn disk_path(url: &str, size: u32) -> PathBuf {
        let dir = cache_dir().join("covers");
        let _ = fs::create_dir_all(&dir);
        let mut hasher = Sha256::new();
        hasher.update(url.as_bytes());
        let hash = hasher.finalize();
        let mut hex = String::with_capacity(24);
        for b in &hash[..12] {
            hex.push_str(&format!("{b:02x}"));
        }
        dir.join(format!("{hex}_sq{size}.jpg"))
    }

    pub fn get_ram(&self, url: &str, size: u32) -> Option<gdk::Texture> {
        let key = format!("{url}@{size}");
        self.textures.borrow_mut().get(&key).cloned()
    }

    pub fn load_into<F>(&self, url: String, size: u32, on_ready: F)
    where
        F: Fn(gdk::Texture) + 'static,
    {
        if url.trim().is_empty() {
            return;
        }
        if let Some(tex) = self.get_ram(&url, size) {
            on_ready(tex);
            return;
        }

        let key = format!("{url}@{size}");
        let library = self.library.clone();
        let http = self.http.clone();
        let textures = self.textures.clone();
        let handle = self.runtime.clone();
        let sem = self.sem.clone();
        let in_flight = self.in_flight.clone();

        glib::spawn_future_local(async move {
            let (tx, rx) = async_channel::bounded::<Option<DecodedRgb>>(1);
            let key_bg = key.clone();
            handle.spawn(async move {
                let is_leader = {
                    let mut map = in_flight.lock().await;
                    if let Some(waiters) = map.get_mut(&key_bg) {
                        waiters.push(tx);
                        false
                    } else {
                        map.insert(key_bg.clone(), vec![tx]);
                        true
                    }
                };
                if !is_leader {
                    return;
                }

                let decoded = {
                    let _permit = sem.acquire().await.ok();
                    if url.starts_with("spozone-art:") {
                        tokio::task::spawn_blocking(move || {
                            let jpeg = library.playlist_jpeg(&url)?;
                            let image = image::load_from_memory(&jpeg).ok()?.resize_exact(
                                size,
                                size,
                                FilterType::Triangle,
                            );
                            Some(DecodedRgb {
                                width: size,
                                height: size,
                                bytes: glib::Bytes::from_owned(image.into_rgb8().into_raw()),
                            })
                        })
                        .await
                        .ok()
                        .flatten()
                    } else {
                        let path = Self::disk_path(&url, size);
                        fetch_and_decode_rgb(&http, &url, &path, size).await
                    }
                };

                let waiters = in_flight.lock().await.remove(&key_bg).unwrap_or_default();
                for waiter in waiters {
                    let _ = waiter.send(decoded.clone()).await;
                }
            });

            if let Ok(Some(rgb)) = rx.recv().await {
                let cached = textures.borrow_mut().get(&key).cloned();
                if let Some(tex) = cached {
                    on_ready(tex);
                    return;
                }
                let gbytes = rgb.bytes;
                let stride = (rgb.width as usize) * 3;
                let texture = gdk::MemoryTexture::new(
                    rgb.width as i32,
                    rgb.height as i32,
                    gdk::MemoryFormat::R8g8b8,
                    &gbytes,
                    stride,
                )
                .upcast::<gdk::Texture>();
                textures.borrow_mut().put(key, texture.clone());
                on_ready(texture);
            }
        });
    }
}

pub async fn ensure_cover_file(http: &reqwest::Client, url: &str, size: u32) -> Option<PathBuf> {
    if url.trim().is_empty() {
        return None;
    }
    let path = ImageCache::disk_path(url, size);
    if path.exists() {
        return Some(path);
    }
    fetch_and_save_jpeg(http, url, &path, size).await?;
    Some(path)
}

async fn fetch_and_decode_rgb(
    http: &reqwest::Client,
    url: &str,
    path: &Path,
    size: u32,
) -> Option<DecodedRgb> {
    if let Ok(bytes) = tokio::fs::read(path).await
        && !bytes.is_empty()
    {
        let cached = tokio::task::spawn_blocking(move || {
            let img = image::load_from_memory(&bytes).ok()?;
            let rgb = img.to_rgb8();
            let (w, h) = rgb.dimensions();
            Some(DecodedRgb {
                width: w,
                height: h,
                bytes: glib::Bytes::from_owned(rgb.into_raw()),
            })
        })
        .await
        .ok()
        .flatten();
        if cached.is_some() {
            return cached;
        }
    }

    let raw = download_cover(http, url).await?;
    let path_c = path.to_path_buf();

    tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&raw).ok()?;
        let resized = img.resize_to_fill(size, size, FilterType::Triangle);
        let mut out = Cursor::new(Vec::new());
        if resized.write_to(&mut out, ImageFormat::Jpeg).is_ok() {
            let _ = save_cover(&path_c, out.into_inner());
        }
        let rgb = resized.to_rgb8();
        let (w, h) = rgb.dimensions();
        Some(DecodedRgb {
            width: w,
            height: h,
            bytes: glib::Bytes::from_owned(rgb.into_raw()),
        })
    })
    .await
    .ok()
    .flatten()
}

async fn fetch_and_save_jpeg(
    http: &reqwest::Client,
    url: &str,
    path: &Path,
    size: u32,
) -> Option<()> {
    let raw = download_cover(http, url).await?;
    let path_c = path.to_path_buf();

    tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&raw).ok()?;
        let resized = img.resize_to_fill(size, size, FilterType::Triangle);
        let mut out = Cursor::new(Vec::new());
        resized.write_to(&mut out, ImageFormat::Jpeg).ok()?;
        save_cover(&path_c, out.into_inner()).ok()?;
        Some(())
    })
    .await
    .ok()
    .flatten()
}

async fn download_cover(http: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let mut resp = http.get(url).send().await.ok()?.error_for_status().ok()?;
    if resp.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

fn save_cover(path: &Path, data: Vec<u8>) -> std::io::Result<()> {
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    let seq = WRITES.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), seq));
    if let Err(e) = fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    if seq % 64 == 63 {
        prune_disk_cache();
    }
    Ok(())
}

fn prune_disk_cache() {
    let dir = cache_dir().join("covers");
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
            && entry.path().extension().is_some_and(|ext| ext == "jpg")
        {
            let len = meta.len();
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total = total.saturating_add(len);
            files.push((entry.path(), len, mtime));
        }
    }
    if total <= MAX_DISK_CACHE_BYTES {
        return;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    for (path, len, _) in files {
        if total <= MAX_DISK_CACHE_BYTES * 8 / 10 {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

pub enum ArtSource {
    File(PathBuf),
    Covers(Vec<String>),
}

fn compose_art(paths: &[PathBuf]) -> Result<Vec<u8>, String> {
    use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
    let cells: &[(u32, u32, u32, u32)] = match paths.len() {
        1 => &[(0, 0, 512, 512)],
        2 => &[(0, 0, 256, 512), (256, 0, 256, 512)],
        3 => &[(0, 0, 256, 512), (256, 0, 256, 256), (256, 256, 256, 256)],
        4 => &[
            (0, 0, 256, 256),
            (256, 0, 256, 256),
            (0, 256, 256, 256),
            (256, 256, 256, 256),
        ],
        _ => return Err("Elige entre una y cuatro portadas.".into()),
    };
    let mut out = image::RgbImage::new(512, 512);
    for (path, &(x, y, w, h)) in paths.iter().zip(cells) {
        if !path.is_file() || path.metadata().map_err(|e| e.to_string())?.len() > 24 * 1024 * 1024 {
            return Err("Elige una imagen de hasta 24 MB.".into());
        }
        let mut reader = ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .map_err(|_| "No se pudo abrir la imagen.")?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(96 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader
            .into_decoder()
            .map_err(|_| "Prueba con una imagen JPG, PNG o WebP más pequeña.")?;
        let (iw, ih) = decoder.dimensions();
        if iw == 0 || ih == 0 || decoder.total_bytes() > 96 * 1024 * 1024 {
            return Err("La imagen es demasiado grande o está dañada.".into());
        }
        let orientation = decoder.orientation().ok();
        let mut img =
            DynamicImage::from_decoder(decoder).map_err(|_| "No se pudo leer la imagen.")?;
        if let Some(o) = orientation {
            img.apply_orientation(o);
        }
        // Recortar antes de escalar evita crear panorámicas intermedias enormes.
        let cw = img.width().min(img.height() * w / h).max(1);
        let ch = img.height().min(img.width() * h / w).max(1);
        let crop = image::imageops::crop_imm(
            &img,
            (img.width() - cw) / 2,
            (img.height() - ch) / 2,
            cw,
            ch,
        );
        let tile = image::imageops::resize(&*crop, w, h, FilterType::Triangle);
        image::imageops::replace(
            &mut out,
            &DynamicImage::ImageRgba8(tile).into_rgb8(),
            x as i64,
            y as i64,
        );
    }
    let mut jpeg = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&out)
        .map_err(|e| e.to_string())?;
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_local_art_and_preserves_mosaic_order() {
        let d = tempfile::tempdir().unwrap();
        let mut paths = vec![];
        for (i, colour) in [[245, 10, 10], [10, 245, 10], [10, 10, 245], [245, 245, 245]]
            .into_iter()
            .enumerate()
        {
            let path = d.path().join(format!("{i}.png"));
            image::RgbImage::from_pixel(100, 70, image::Rgb(colour))
                .save(&path)
                .unwrap();
            paths.push(path);
        }
        for n in 1..=4 {
            let bytes = compose_art(&paths[..n]).unwrap();
            let img = image::load_from_memory(&bytes).unwrap().into_rgb8();
            assert_eq!(img.dimensions(), (512, 512));
            assert!(img.get_pixel(100, 100)[0] > 230);
            if n >= 2 {
                assert!(img.get_pixel(410, 100)[1] > 230);
            }
            if n == 3 {
                assert!(img.get_pixel(410, 400)[2] > 230);
            }
            if n == 4 {
                assert!(img.get_pixel(100, 400)[2] > 230);
            }
        }
        std::fs::write(&paths[0], b"not an image").unwrap();
        assert!(compose_art(&paths).is_err());
    }
}
