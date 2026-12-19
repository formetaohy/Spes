use crate::loader::{
    Completion, DecodedImage, FileFingerprint, Job, LoadMode, Notifier, RasterKey, StreamCounters,
    WatchEntry, WatchThread, submit,
};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use spes_geometry::Size;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Debug, PartialEq)]
pub struct ImageData {
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
}

impl ImageData {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        assert!(width > 0 && height > 0, "image dimensions are positive");
        assert_eq!(
            pixels.len(),
            width as usize * height as usize * 4,
            "image pixels are RGBA8"
        );
        Self {
            width,
            height,
            pixels: Arc::from(pixels),
        }
    }

    pub fn from_encoded(bytes: &[u8]) -> Self {
        let decoded = image::load_from_memory(bytes).expect("the image bytes decode");
        let rgba = decoded.to_rgba8();
        Self::new(rgba.width(), rgba.height(), rgba.into_raw())
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub(crate) fn bytes(&self) -> usize {
        self.pixels.len()
    }
}

#[derive(Clone, Debug)]
pub enum ImageSource {
    Raster(ImageData),
    Vector(String),
    Encoded(Vec<u8>),
}

impl ImageSource {
    pub fn from_encoded(bytes: &[u8]) -> Self {
        Self::Encoded(bytes.to_vec())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageIntrinsic {
    pub id: u64,
    pub version: u64,
    pub size: Size,
    pub vector: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationTiming {
    delays_ms: Vec<f32>,
    loop_count: Option<u32>,
}

impl AnimationTiming {
    pub(crate) fn new(delays_ms: Vec<f32>, loop_count: Option<u32>) -> Self {
        assert!(
            !delays_ms.is_empty(),
            "an animated image carries at least one frame"
        );
        assert!(
            delays_ms.iter().all(|delay| *delay >= 1.0),
            "animation frame delays are positive milliseconds"
        );
        Self {
            delays_ms,
            loop_count,
        }
    }

    pub fn frame_count(&self) -> usize {
        self.delays_ms.len()
    }

    pub fn delays_ms(&self) -> &[f32] {
        &self.delays_ms
    }

    pub fn delay_ms(&self, frame: usize) -> f32 {
        self.delays_ms[frame]
    }

    pub fn loop_count(&self) -> Option<u32> {
        self.loop_count
    }

    pub fn total_ms(&self) -> f32 {
        self.delays_ms.iter().sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImageState {
    Loading { received: u64, total: Option<u64> },
    Ready(ImageIntrinsic),
}

#[derive(Clone)]
pub(crate) enum AssetSource {
    Raster(Arc<ImageData>),
    Vector(String),
    Encoded(Arc<[u8]>),
    Loading,
}

pub(crate) struct RasterEntry {
    pub data: Arc<ImageData>,
    pub last_used: u64,
}

pub(crate) struct ImageAsset {
    pub id: u64,
    pub version: u64,
    pub source: AssetSource,
    pub size: Option<Size>,
    pub vector: bool,
    pub decoded: Option<Arc<ImageData>>,
    pub frames: Option<Vec<Arc<ImageData>>>,
    pub animation: Option<AnimationTiming>,
    pub rasters: HashMap<RasterKey, RasterEntry>,
    pub last_used: u64,
    pub watch_generation: Option<Arc<AtomicU64>>,
    pub watch_path: Option<PathBuf>,
    pub progress: Option<Arc<StreamCounters>>,
}

pub struct ImageStore {
    assets: HashMap<String, ImageAsset>,
    id_versions: HashMap<u64, u64>,
    id_names: HashMap<u64, String>,
    next_id: u64,
    frame: u64,
    revision: u64,
    sender: Sender<Completion>,
    receiver: Receiver<Completion>,
    notify: Arc<Notifier>,
    watch: Option<WatchThread>,
    pending_rasters: HashSet<RasterKey>,
    pending_decodes: HashSet<(u64, u64)>,
}

impl Default for ImageStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageStore {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            assets: HashMap::new(),
            id_versions: HashMap::new(),
            id_names: HashMap::new(),
            next_id: 0,
            frame: 0,
            revision: 0,
            sender,
            receiver,
            notify: Arc::new(Notifier::new()),
            watch: None,
            pending_rasters: HashSet::new(),
            pending_decodes: HashSet::new(),
        }
    }

    pub fn set_notifier(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        self.notify.set(notify);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn replace_existing(&mut self, name: &str) {
        if let Some(watcher) = &self.watch {
            watcher.remove(name);
        }
        if let Some(old) = self.assets.remove(name) {
            self.id_versions.remove(&old.id);
            self.id_names.remove(&old.id);
            self.pending_rasters.retain(|key| key.asset != old.id);
            self.pending_decodes.retain(|(asset, _)| *asset != old.id);
        }
    }

    fn register(&mut self, name: String, asset: ImageAsset) {
        self.id_versions.insert(asset.id, asset.version);
        self.id_names.insert(asset.id, name.clone());
        self.assets.insert(name, asset);
    }

    fn submit(&self, job: Job) {
        submit(job, self.sender.clone(), Arc::clone(&self.notify));
    }

    fn ensure_watcher(&mut self) -> &WatchThread {
        if self.watch.is_none() {
            self.watch = Some(WatchThread::spawn(
                self.sender.clone(),
                Arc::clone(&self.notify),
            ));
        }
        self.watch.as_ref().expect("the watcher exists")
    }

    fn clear_pending_asset(&mut self, asset: u64) {
        self.pending_rasters.retain(|key| key.asset != asset);
        self.pending_decodes.retain(|(id, _)| *id != asset);
    }

    pub fn insert(&mut self, name: impl Into<String>, source: ImageSource) {
        let name = name.into();
        assert!(!name.is_empty(), "an image name is not empty");
        self.replace_existing(&name);
        match source {
            ImageSource::Raster(data) => {
                let size = Size::new(data.width as f32, data.height as f32);
                let id = self.alloc_id();
                self.register(
                    name,
                    ImageAsset {
                        id,
                        version: 1,
                        source: AssetSource::Raster(Arc::new(data)),
                        size: Some(size),
                        vector: false,
                        decoded: None,
                        frames: None,
                        animation: None,
                        rasters: HashMap::new(),
                        last_used: self.frame,
                        watch_generation: None,
                        watch_path: None,
                        progress: None,
                    },
                );
            }
            ImageSource::Vector(svg) => {
                let size = parse_svg_result(&svg)
                    .unwrap_or_else(|message| panic!("the vector image is valid SVG: {message}"));
                let id = self.alloc_id();
                self.register(
                    name,
                    ImageAsset {
                        id,
                        version: 1,
                        source: AssetSource::Vector(svg),
                        size: Some(size),
                        vector: true,
                        decoded: None,
                        frames: None,
                        animation: None,
                        rasters: HashMap::new(),
                        last_used: self.frame,
                        watch_generation: None,
                        watch_path: None,
                        progress: None,
                    },
                );
            }
            ImageSource::Encoded(bytes) => {
                let bytes: Arc<[u8]> = Arc::from(bytes);
                let id = self.alloc_id();
                self.register(
                    name.clone(),
                    ImageAsset {
                        id,
                        version: 1,
                        source: AssetSource::Encoded(Arc::clone(&bytes)),
                        size: None,
                        vector: false,
                        decoded: None,
                        frames: None,
                        animation: None,
                        rasters: HashMap::new(),
                        last_used: self.frame,
                        watch_generation: None,
                        watch_path: None,
                        progress: None,
                    },
                );
                self.submit(Job::DecodeRaster {
                    name,
                    asset: id,
                    version: 1,
                    generation: None,
                    mode: LoadMode::Initial,
                    bytes,
                });
            }
        }
        self.revision += 1;
    }

    pub fn load_vector(&mut self, name: impl Into<String>, svg: impl Into<String>) {
        let name = name.into();
        assert!(!name.is_empty(), "an image name is not empty");
        let svg = svg.into();
        self.replace_existing(&name);
        let id = self.alloc_id();
        self.register(
            name.clone(),
            ImageAsset {
                id,
                version: 1,
                source: AssetSource::Vector(svg.clone()),
                size: None,
                vector: true,
                decoded: None,
                frames: None,
                animation: None,
                rasters: HashMap::new(),
                last_used: self.frame,
                watch_generation: None,
                watch_path: None,
                progress: None,
            },
        );
        self.submit(Job::ParseVector {
            name,
            asset: id,
            version: 1,
            generation: None,
            mode: LoadMode::Initial,
            svg,
        });
        self.revision += 1;
    }

    pub fn load_path(&mut self, name: impl Into<String>, path: impl Into<PathBuf>) {
        let name = name.into();
        let path = path.into();
        assert!(!name.is_empty(), "an image name is not empty");
        self.replace_existing(&name);
        let id = self.alloc_id();
        self.register(
            name.clone(),
            ImageAsset {
                id,
                version: 1,
                source: AssetSource::Loading,
                size: None,
                vector: false,
                decoded: None,
                frames: None,
                animation: None,
                rasters: HashMap::new(),
                last_used: self.frame,
                watch_generation: None,
                watch_path: Some(path.clone()),
                progress: None,
            },
        );
        self.submit(Job::LoadPath {
            name,
            asset: id,
            version: 1,
            generation: None,
            mode: LoadMode::Initial,
            path,
        });
        self.revision += 1;
    }

    pub fn watch_path(&mut self, name: impl Into<String>, path: impl Into<PathBuf>) {
        let name = name.into();
        let path = path.into();
        assert!(!name.is_empty(), "an image name is not empty");
        let fingerprint = FileFingerprint::read(&path)
            .unwrap_or_else(|message| panic!("the watched image is readable: {message}"));
        self.replace_existing(&name);
        let id = self.alloc_id();
        let generation = Arc::new(AtomicU64::new(1));
        self.register(
            name.clone(),
            ImageAsset {
                id,
                version: 1,
                source: AssetSource::Loading,
                size: None,
                vector: false,
                decoded: None,
                frames: None,
                animation: None,
                rasters: HashMap::new(),
                last_used: self.frame,
                watch_generation: Some(Arc::clone(&generation)),
                watch_path: Some(path.clone()),
                progress: None,
            },
        );
        self.ensure_watcher().add(WatchEntry {
            name: name.clone(),
            asset: id,
            path: path.clone(),
            fingerprint,
            generation,
        });
        self.submit(Job::LoadPath {
            name,
            asset: id,
            version: 1,
            generation: Some(1),
            mode: LoadMode::Initial,
            path,
        });
        self.revision += 1;
    }

    pub fn load_stream(
        &mut self,
        name: impl Into<String>,
        reader: Box<dyn Read + Send>,
        total: Option<u64>,
    ) {
        let name = name.into();
        assert!(!name.is_empty(), "an image name is not empty");
        self.replace_existing(&name);
        let id = self.alloc_id();
        let progress = Arc::new(StreamCounters::new(total));
        self.register(
            name.clone(),
            ImageAsset {
                id,
                version: 1,
                source: AssetSource::Loading,
                size: None,
                vector: false,
                decoded: None,
                frames: None,
                animation: None,
                rasters: HashMap::new(),
                last_used: self.frame,
                watch_generation: None,
                watch_path: None,
                progress: Some(Arc::clone(&progress)),
            },
        );
        self.submit(Job::Stream {
            name,
            asset: id,
            version: 1,
            generation: None,
            mode: LoadMode::Initial,
            reader,
            total,
            progress,
        });
        self.revision += 1;
    }

    pub fn reload(&mut self, name: &str) -> bool {
        let Some(asset) = self.assets.get(name) else {
            return false;
        };
        let id = asset.id;
        let version = asset.version;
        let path = asset.watch_path.clone();
        let source = asset.source.clone();
        let watched = asset.watch_generation.is_some();
        if watched
            && self
                .watch
                .as_ref()
                .is_some_and(|watcher| watcher.trigger(name))
        {
            return true;
        }
        if let Some(path) = path {
            self.submit(Job::LoadPath {
                name: name.to_string(),
                asset: id,
                version,
                generation: None,
                mode: LoadMode::Reload,
                path,
            });
            return true;
        }
        match source {
            AssetSource::Vector(svg) => {
                self.submit(Job::ParseVector {
                    name: name.to_string(),
                    asset: id,
                    version,
                    generation: None,
                    mode: LoadMode::Reload,
                    svg,
                });
                true
            }
            AssetSource::Encoded(bytes) => {
                self.submit(Job::DecodeRaster {
                    name: name.to_string(),
                    asset: id,
                    version,
                    generation: None,
                    mode: LoadMode::Reload,
                    bytes,
                });
                true
            }
            AssetSource::Raster(_) | AssetSource::Loading => false,
        }
    }

    pub fn remove(&mut self, name: &str) -> bool {
        if let Some(watcher) = &self.watch {
            watcher.remove(name);
        }
        let Some(asset) = self.assets.remove(name) else {
            return false;
        };
        self.id_versions.remove(&asset.id);
        self.id_names.remove(&asset.id);
        self.pending_rasters.retain(|key| key.asset != asset.id);
        self.pending_decodes.retain(|(id, _)| *id != asset.id);
        self.revision += 1;
        true
    }

    pub fn contains(&self, name: &str) -> bool {
        self.assets.contains_key(name)
    }

    pub fn intrinsic(&self, name: &str) -> Option<ImageIntrinsic> {
        self.assets.get(name).and_then(|asset| {
            asset.size.map(|size| ImageIntrinsic {
                id: asset.id,
                version: asset.version,
                size,
                vector: asset.vector,
            })
        })
    }

    pub fn state(&self, name: &str) -> Option<ImageState> {
        let asset = self.assets.get(name)?;
        match asset.size {
            Some(size) => Some(ImageState::Ready(ImageIntrinsic {
                id: asset.id,
                version: asset.version,
                size,
                vector: asset.vector,
            })),
            None => Some(ImageState::Loading {
                received: asset
                    .progress
                    .as_ref()
                    .map_or(0, |progress| progress.received()),
                total: asset.progress.as_ref().and_then(|progress| progress.total),
            }),
        }
    }

    pub fn animation_timing(&self, name: &str) -> Option<&AnimationTiming> {
        self.assets.get(name)?.animation.as_ref()
    }

    pub fn is_animated(&self, name: &str) -> bool {
        self.animation_timing(name).is_some()
    }

    pub fn animation_frame_count(&self, name: &str) -> Option<usize> {
        self.animation_timing(name)
            .map(AnimationTiming::frame_count)
    }

    pub fn progress(&self, name: &str) -> Option<(u64, Option<u64>)> {
        let progress = self.assets.get(name)?.progress.as_ref()?;
        Some((progress.received(), progress.total))
    }

    pub fn image_data(&mut self, name: &str) -> Option<ImageData> {
        self.raster_data(name, None).map(|data| (*data).clone())
    }

    pub(crate) fn asset(&self, name: &str) -> Option<&ImageAsset> {
        self.assets.get(name)
    }

    pub(crate) fn asset_version(&self, asset_id: u64) -> Option<u64> {
        self.id_versions.get(&asset_id).copied()
    }

    pub(crate) fn touch_key(&mut self, key: &RasterKey) {
        let Some(name) = self.id_names.get(&key.asset).cloned() else {
            return;
        };
        let Some(asset) = self.assets.get_mut(&name) else {
            return;
        };
        if asset.version != key.version {
            return;
        }
        asset.last_used = self.frame;
        if key.width > 0
            && key.height > 0
            && let Some(entry) = asset.rasters.get_mut(key)
        {
            entry.last_used = self.frame;
        }
    }

    pub(crate) fn raster_data(
        &mut self,
        name: &str,
        target: Option<(u32, u32)>,
    ) -> Option<Arc<ImageData>> {
        self.raster_frame(name, target, 0)
    }

    pub(crate) fn raster_frame(
        &mut self,
        name: &str,
        target: Option<(u32, u32)>,
        frame_index: u32,
    ) -> Option<Arc<ImageData>> {
        let frame = self.frame;
        enum Pending {
            None,
            Vector(RasterKey, String),
            Cached(u64, u64, Arc<[u8]>),
        }
        let (asset_id, version, pending) = {
            let asset = self
                .assets
                .get_mut(name)
                .unwrap_or_else(|| panic!("the image {name:?} is registered"));
            asset.last_used = frame;
            match &asset.source {
                AssetSource::Raster(data) => return Some(Arc::clone(data)),
                AssetSource::Vector(svg) => {
                    asset.size?;
                    let (width, height) =
                        target.expect("a vector image request carries target dimensions");
                    let key = RasterKey {
                        asset: asset.id,
                        version: asset.version,
                        width,
                        height,
                        frame: 0,
                    };
                    if let Some(entry) = asset.rasters.get_mut(&key) {
                        entry.last_used = frame;
                        return Some(Arc::clone(&entry.data));
                    }
                    let pending = if self.pending_rasters.insert(key) {
                        Pending::Vector(key, svg.clone())
                    } else {
                        Pending::None
                    };
                    (asset.id, asset.version, pending)
                }
                AssetSource::Encoded(bytes) => {
                    asset.size?;
                    if asset.animation.is_some() {
                        if let Some(frames) = &asset.frames {
                            let index = (frame_index as usize) % frames.len();
                            return Some(Arc::clone(&frames[index]));
                        }
                    } else if let Some(data) = &asset.decoded {
                        return Some(Arc::clone(data));
                    }
                    let key = (asset.id, asset.version);
                    let pending = if self.pending_decodes.insert(key) {
                        Pending::Cached(asset.id, asset.version, Arc::clone(bytes))
                    } else {
                        Pending::None
                    };
                    (asset.id, asset.version, pending)
                }
                AssetSource::Loading => return None,
            }
        };
        match pending {
            Pending::None => {}
            Pending::Vector(key, svg) => {
                self.submit(Job::RasterizeVector {
                    name: name.to_string(),
                    asset: asset_id,
                    version,
                    key,
                    svg,
                });
            }
            Pending::Cached(asset, version, bytes) => {
                self.submit(Job::DecodeCached {
                    name: name.to_string(),
                    asset,
                    version,
                    bytes,
                });
            }
        }
        None
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(completion) = self.receiver.try_recv() {
            changed |= self.apply(completion);
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn apply(&mut self, completion: Completion) -> bool {
        match completion {
            Completion::RasterLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                source,
                data,
            } => {
                let Some(record) = self.assets.get_mut(&name) else {
                    return false;
                };
                if record.id != asset || !accept_generation(record, version, generation) {
                    return false;
                }
                let bytes = source.unwrap_or_else(|| match &record.source {
                    AssetSource::Encoded(bytes) => Arc::clone(bytes),
                    _ => panic!("a raster reload carries its encoded source"),
                });
                record.source = AssetSource::Encoded(bytes);
                record.size = Some(data.size());
                record.vector = false;
                set_decoded(record, data);
                record.rasters.clear();
                record.progress = None;
                if mode == LoadMode::Reload {
                    record.version += 1;
                }
                self.id_versions.insert(asset, record.version);
                self.clear_pending_asset(asset);
                true
            }
            Completion::VectorLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                svg,
                size,
            } => {
                let Some(record) = self.assets.get_mut(&name) else {
                    return false;
                };
                if record.id != asset || !accept_generation(record, version, generation) {
                    return false;
                }
                record.source = AssetSource::Vector(svg);
                record.size = Some(size);
                record.vector = true;
                record.decoded = None;
                record.rasters.clear();
                record.progress = None;
                if mode == LoadMode::Reload {
                    record.version += 1;
                }
                self.id_versions.insert(asset, record.version);
                self.clear_pending_asset(asset);
                true
            }
            Completion::Rasterized {
                name,
                asset,
                version,
                key,
                data,
            } => {
                self.pending_rasters.remove(&key);
                let Some(record) = self.assets.get_mut(&name) else {
                    return false;
                };
                if record.id != asset || record.version != version {
                    return false;
                }
                record.rasters.insert(
                    key,
                    RasterEntry {
                        data: Arc::new(data),
                        last_used: self.frame,
                    },
                );
                true
            }
            Completion::CachedDecoded {
                name,
                asset,
                version,
                data,
            } => {
                self.pending_decodes.remove(&(asset, version));
                let Some(record) = self.assets.get_mut(&name) else {
                    return false;
                };
                if record.id != asset || record.version != version {
                    return false;
                }
                if record.decoded.is_some() || record.frames.is_some() {
                    return false;
                }
                record.size = Some(data.size());
                set_decoded(record, data);
                true
            }
            Completion::Failed {
                name,
                asset,
                version,
                generation,
                mode,
                message,
            } => {
                let Some(record) = self.assets.get(&name) else {
                    return false;
                };
                if record.id != asset {
                    return false;
                }
                if let Some(watch) = &record.watch_generation {
                    if let Some(generation) = generation {
                        if generation != watch.load(Ordering::SeqCst) {
                            return false;
                        }
                    } else if record.version != version {
                        return false;
                    }
                } else if record.version != version {
                    return false;
                }
                let _ = mode;
                panic!("the image {name:?} failed to load: {message}");
            }
        }
    }

    pub fn memory_bytes(&self) -> usize {
        let mut total = 0;
        for asset in self.assets.values() {
            match &asset.source {
                AssetSource::Raster(data) => total += data.bytes(),
                AssetSource::Encoded(_) => {
                    if let Some(frames) = &asset.frames {
                        for frame in frames {
                            total += frame.bytes();
                        }
                    } else if let Some(data) = &asset.decoded {
                        total += data.bytes();
                    }
                }
                AssetSource::Vector(_) => {
                    for entry in asset.rasters.values() {
                        total += entry.data.bytes();
                    }
                }
                AssetSource::Loading => {}
            }
        }
        total
    }

    pub fn evict_oldest(&mut self) -> bool {
        enum Victim {
            Decoded(String),
            Frames(String),
            Raster(String, RasterKey),
        }
        let mut best: Option<(u64, Victim)> = None;
        for (name, asset) in &self.assets {
            if matches!(asset.source, AssetSource::Encoded(_)) && asset.last_used < self.frame {
                let victim = if asset.frames.is_some() {
                    Some(Victim::Frames(name.clone()))
                } else if asset.decoded.is_some() {
                    Some(Victim::Decoded(name.clone()))
                } else {
                    None
                };
                if let Some(victim) = victim {
                    let key = (asset.last_used, victim);
                    if best.as_ref().is_none_or(|(time, _)| key.0 < *time) {
                        best = Some(key);
                    }
                }
            }
            if matches!(asset.source, AssetSource::Vector(_)) {
                for (raster, entry) in &asset.rasters {
                    if entry.last_used < self.frame {
                        let key = (entry.last_used, Victim::Raster(name.clone(), *raster));
                        if best.as_ref().is_none_or(|(time, _)| key.0 < *time) {
                            best = Some(key);
                        }
                    }
                }
            }
        }
        let Some((_, victim)) = best else {
            return false;
        };
        match victim {
            Victim::Decoded(name) => {
                let asset = self.assets.get_mut(&name).expect("the victim asset exists");
                asset.decoded = None;
            }
            Victim::Frames(name) => {
                let asset = self.assets.get_mut(&name).expect("the victim asset exists");
                asset.frames = None;
            }
            Victim::Raster(name, key) => {
                let asset = self.assets.get_mut(&name).expect("the victim asset exists");
                asset.rasters.remove(&key);
            }
        }
        true
    }
}

fn set_decoded(record: &mut ImageAsset, decoded: DecodedImage) {
    match decoded {
        DecodedImage::Static(data) => {
            record.decoded = Some(Arc::new(data));
            record.frames = None;
            record.animation = None;
        }
        DecodedImage::Animated { frames, timing } => {
            record.decoded = None;
            record.frames = Some(frames.into_iter().map(Arc::new).collect());
            record.animation = Some(timing);
        }
    }
}

impl Drop for ImageStore {
    fn drop(&mut self) {
        self.watch = None;
    }
}

fn accept_generation(record: &ImageAsset, version: u64, generation: Option<u64>) -> bool {
    match &record.watch_generation {
        Some(watch) => generation == Some(watch.load(Ordering::SeqCst)),
        None => record.version == version,
    }
}

pub(crate) fn parse_svg_result(svg: &str) -> Result<Size, String> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .map_err(|error| format!("invalid SVG: {error}"))?;
    let size = tree.size();
    let size = Size::new(size.width(), size.height());
    assert!(
        size.width > 0.0 && size.height > 0.0,
        "the vector image has a positive intrinsic size"
    );
    Ok(size)
}

pub(crate) fn rasterize_svg_result(
    svg: &str,
    width: u32,
    height: u32,
) -> Result<ImageData, String> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .map_err(|error| format!("invalid SVG: {error}"))?;
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| "the raster target has an invalid size".to_string())?;
    let scale_x = width as f32 / tree.size().width();
    let scale_y = height as f32 / tree.size().height();
    resvg::render(
        &tree,
        Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    Ok(ImageData::new(width, height, pixmap.take_demultiplied()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_ready(store: &mut ImageStore, name: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while store.intrinsic(name).is_none() || store.raster_data(name, None).is_none() {
            store.poll();
            assert!(Instant::now() < deadline, "image {name:?} became ready");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            pixels.extend_from_slice(&color);
        }
        let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn gif(frames: &[([u8; 4], u16)], repeat: image::codecs::gif::Repeat) -> Vec<u8> {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, RgbaImage};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(repeat).unwrap();
            for (color, delay_ms) in frames {
                let mut image = RgbaImage::new(2, 2);
                for pixel in image.pixels_mut() {
                    *pixel = image::Rgba(*color);
                }
                encoder
                    .encode_frame(Frame::from_parts(
                        image,
                        0,
                        0,
                        Delay::from_numer_denom_ms(u32::from(*delay_ms), 1),
                    ))
                    .unwrap();
            }
        }
        bytes
    }

    fn apng(frames: &[([u8; 4], u16)], plays: u32) -> Vec<u8> {
        use png::{BitDepth, ColorType, Encoder};
        let mut bytes = Vec::new();
        {
            let mut encoder = Encoder::new(&mut bytes, 2, 2);
            encoder.set_color(ColorType::Rgba);
            encoder.set_depth(BitDepth::Eight);
            encoder.set_animated(frames.len() as u32, plays).unwrap();
            let mut writer = encoder.write_header().unwrap();
            for (color, delay_ms) in frames {
                writer.set_frame_delay(*delay_ms, 1000).unwrap();
                let mut data = Vec::new();
                for _ in 0..4 {
                    data.extend_from_slice(color);
                }
                writer.write_image_data(&data).unwrap();
            }
            writer.finish().unwrap();
        }
        bytes
    }

    #[test]
    fn encodes_and_registers_rasters_and_vectors() {
        let data = ImageData::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let mut store = ImageStore::new();
        store.insert("raster", ImageSource::Raster(data));
        let raster = store.intrinsic("raster").unwrap();
        assert_eq!(raster.size, Size::new(2.0, 1.0));
        assert!(!raster.vector);
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="#ff0000"/></svg>"##;
        store.insert("icon", ImageSource::Vector(svg.into()));
        let vector = store.intrinsic("icon").unwrap();
        assert_eq!(vector.size, Size::new(10.0, 20.0));
        assert!(vector.vector);
        let rendered = rasterize_svg_result(svg, 5, 10).unwrap();
        assert_eq!((rendered.width(), rendered.height()), (5, 10));
        assert!(rendered.pixels()[0] > 200);
        assert!(store.remove("icon"));
        assert!(store.intrinsic("icon").is_none());
    }

    #[test]
    fn decodes_encoded_images_and_rasterizes_vectors_asynchronously() {
        let mut store = ImageStore::new();
        let bytes = png(3, 2, [20, 120, 220, 255]);
        store.insert("photo", ImageSource::Encoded(bytes));
        assert!(matches!(
            store.state("photo"),
            Some(ImageState::Loading { .. })
        ));
        wait_ready(&mut store, "photo");
        let intrinsic = store.intrinsic("photo").unwrap();
        assert_eq!(intrinsic.size, Size::new(3.0, 2.0));
        assert!(!intrinsic.vector);
        let data = store.raster_data("photo", None).unwrap();
        assert_eq!(data.pixels()[0], 20);

        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#00ff00"/></svg>"##;
        store.load_vector("icon", svg);
        let deadline = Instant::now() + Duration::from_secs(5);
        while store.intrinsic("icon").is_none() {
            store.poll();
            assert!(Instant::now() < deadline, "vector metadata became ready");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(store.raster_data("icon", Some((16, 16))).is_none());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            store.poll();
            if let Some(data) = store.raster_data("icon", Some((16, 16))) {
                assert_eq!((data.width(), data.height()), (16, 16));
                assert!(data.pixels()[1] > 200);
                break;
            }
            assert!(Instant::now() < deadline, "vector raster became ready");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn streams_chunks_without_blocking_and_reports_progress() {
        struct BlockingReader {
            prefix: Vec<u8>,
            released: Option<Receiver<Vec<u8>>>,
        }
        impl Read for BlockingReader {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.prefix.is_empty()
                    && let Some(receiver) = self.released.take()
                {
                    self.prefix = receiver.recv().expect("the stream releases its tail");
                }
                if self.prefix.is_empty() {
                    return Ok(0);
                }
                let count = self.prefix.len().min(buffer.len());
                buffer[..count].copy_from_slice(&self.prefix[..count]);
                self.prefix.drain(..count);
                Ok(count)
            }
        }
        let bytes = png(4, 4, [200, 10, 20, 255]);
        let split = bytes.len() / 2;
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let reader = BlockingReader {
            prefix: bytes[..split].to_vec(),
            released: Some(release_rx),
        };
        let mut store = ImageStore::new();
        store.load_stream("stream", Box::new(reader), Some(bytes.len() as u64));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some((received, total)) = store.progress("stream") {
                assert_eq!(total, Some(bytes.len() as u64));
                if received > 0 {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "stream reported progress");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(store.intrinsic("stream").is_none());
        release_tx.send(bytes[split..].to_vec()).unwrap();
        wait_ready(&mut store, "stream");
        assert_eq!(store.intrinsic("stream").unwrap().size, Size::new(4.0, 4.0));
    }

    #[test]
    fn watches_files_for_hot_reload_and_keeps_latest_generation() {
        let unique = format!(
            "spes-image-reload-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::write(&path, png(2, 2, [255, 0, 0, 255])).unwrap();
        let mut store = ImageStore::new();
        store.watch_path("watched", &path);
        wait_ready(&mut store, "watched");
        assert_eq!(
            store.intrinsic("watched").unwrap().size,
            Size::new(2.0, 2.0)
        );
        let first_version = store
            .assets
            .get("watched")
            .map(|asset| asset.version)
            .unwrap();

        std::thread::sleep(Duration::from_millis(25));
        std::fs::write(&path, png(5, 3, [0, 0, 255, 255])).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            store.poll();
            let asset = store
                .assets
                .get("watched")
                .expect("asset remains registered");
            if asset.version > first_version {
                let data = store.raster_data("watched", None).unwrap();
                assert_eq!(data.width(), 5);
                assert_eq!(data.height(), 3);
                assert_eq!(data.pixels()[2], 255);
                break;
            }
            assert!(Instant::now() < deadline, "watched image hot reloaded");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decodes_animated_gif_and_apng_frames_with_delays() {
        let mut store = ImageStore::new();
        let gif_bytes = gif(
            &[([255, 0, 0, 255], 40), ([0, 0, 255, 255], 80)],
            image::codecs::gif::Repeat::Infinite,
        );
        store.insert("gif", ImageSource::Encoded(gif_bytes));
        wait_ready(&mut store, "gif");
        assert!(store.is_animated("gif"));
        let timing = store.animation_timing("gif").unwrap().clone();
        assert_eq!(timing.frame_count(), 2);
        assert_eq!(timing.delays_ms(), &[40.0, 80.0]);
        assert_eq!(timing.loop_count(), None);
        assert_eq!(timing.total_ms(), 120.0);
        let first = store.raster_frame("gif", None, 0).unwrap();
        let second = store.raster_frame("gif", None, 1).unwrap();
        assert_eq!(&first.pixels()[..4], &[255, 0, 0, 255]);
        assert_eq!(&second.pixels()[..4], &[0, 0, 255, 255]);

        let apng_bytes = apng(&[([10, 20, 30, 255], 50), ([40, 50, 60, 255], 150)], 3);
        store.insert("apng", ImageSource::Encoded(apng_bytes));
        wait_ready(&mut store, "apng");
        assert!(store.is_animated("apng"));
        let timing = store.animation_timing("apng").unwrap().clone();
        assert_eq!(timing.frame_count(), 2);
        assert_eq!(timing.delays_ms(), &[50.0, 150.0]);
        assert_eq!(timing.loop_count(), Some(3));
        let second = store.raster_frame("apng", None, 1).unwrap();
        assert_eq!(&second.pixels()[..4], &[40, 50, 60, 255]);

        store.insert("still", ImageSource::Encoded(png(2, 2, [1, 2, 3, 255])));
        wait_ready(&mut store, "still");
        assert!(!store.is_animated("still"));
    }

    #[test]
    fn evicts_animated_frames_under_budget_and_reloads_lazily() {
        let mut store = ImageStore::new();
        let gif_bytes = gif(
            &[([200, 0, 0, 255], 30), ([0, 200, 0, 255], 60)],
            image::codecs::gif::Repeat::Infinite,
        );
        store.insert("anim", ImageSource::Encoded(gif_bytes));
        wait_ready(&mut store, "anim");
        let budget = store.memory_bytes();
        assert!(budget >= 2 * 2 * 2 * 4);
        store.begin_frame();
        assert!(store.evict_oldest());
        assert_eq!(store.memory_bytes(), 0);
        assert!(store.is_animated("anim"));
        assert!(store.raster_frame("anim", None, 0).is_none());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            store.poll();
            if let Some(frame) = store.raster_frame("anim", None, 1) {
                assert_eq!(&frame.pixels()[..4], &[0, 200, 0, 255]);
                break;
            }
            assert!(Instant::now() < deadline, "evicted animation reloaded");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn watches_animated_files_for_hot_reload() {
        let unique = format!(
            "spes-image-animated-reload-{}-{}.gif",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        let replace = image::codecs::gif::Repeat::Infinite;
        std::fs::write(&path, gif(&[([255, 0, 0, 255], 40)], replace)).unwrap();
        let mut store = ImageStore::new();
        store.watch_path("watched", &path);
        wait_ready(&mut store, "watched");
        assert!(!store.is_animated("watched"));
        let first_version = store.assets.get("watched").unwrap().version;

        std::thread::sleep(Duration::from_millis(25));
        std::fs::write(
            &path,
            gif(&[([0, 0, 255, 255], 20), ([0, 255, 0, 255], 30)], replace),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            store.poll();
            let asset = store.assets.get("watched").unwrap();
            if asset.version > first_version {
                assert!(store.is_animated("watched"));
                let timing = store.animation_timing("watched").unwrap();
                assert_eq!(timing.frame_count(), 2);
                assert_eq!(timing.delays_ms(), &[20.0, 30.0]);
                let frame = store.raster_frame("watched", None, 1).unwrap();
                assert_eq!(&frame.pixels()[..4], &[0, 255, 0, 255]);
                break;
            }
            assert!(Instant::now() < deadline, "animated image hot reloaded");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn evicts_decoded_cache_under_budget_and_reloads_lazily() {
        let mut store = ImageStore::new();
        store.insert("a", ImageSource::Encoded(png(8, 8, [10, 20, 30, 255])));
        wait_ready(&mut store, "a");
        assert!(store.memory_bytes() >= 8 * 8 * 4);
        store.begin_frame();
        assert!(store.evict_oldest());
        assert_eq!(store.memory_bytes(), 0);
        assert!(store.raster_data("a", None).is_none());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            store.poll();
            if let Some(data) = store.raster_data("a", None) {
                assert_eq!(data.width(), 8);
                break;
            }
            assert!(Instant::now() < deadline, "evicted raster reloaded");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
