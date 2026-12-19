use crate::source::{AnimationTiming, ImageData, parse_svg_result, rasterize_svg_result};
use spes_geometry::Size;
use std::collections::VecDeque;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

const WATCH_INTERVAL_MS: u64 = 100;
const STREAM_CHUNK: usize = 64 * 1024;

pub struct Notifier {
    slot: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Notifier {
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(None),
        }
    }

    pub fn set(&self, notify: impl Fn() + Send + Sync + 'static) {
        *self.slot.lock().expect("notifier lock is not poisoned") = Some(Arc::new(notify));
    }

    pub fn notify(&self) {
        let callback = self
            .slot
            .lock()
            .expect("notifier lock is not poisoned")
            .clone();
        if let Some(callback) = callback {
            callback();
        }
    }
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RasterKey {
    pub asset: u64,
    pub version: u64,
    pub width: u32,
    pub height: u32,
    pub frame: u32,
}

pub(crate) enum DecodedImage {
    Static(ImageData),
    Animated {
        frames: Vec<ImageData>,
        timing: AnimationTiming,
    },
}

impl DecodedImage {
    pub fn size(&self) -> Size {
        let data = match self {
            Self::Static(data) => data,
            Self::Animated { frames, .. } => &frames[0],
        };
        Size::new(data.width() as f32, data.height() as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadMode {
    Initial,
    Reload,
}

pub(crate) enum Job {
    DecodeRaster {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        bytes: Arc<[u8]>,
    },
    ParseVector {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        svg: String,
    },
    LoadPath {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        path: PathBuf,
    },
    RasterizeVector {
        name: String,
        asset: u64,
        version: u64,
        key: RasterKey,
        svg: String,
    },
    DecodeCached {
        name: String,
        asset: u64,
        version: u64,
        bytes: Arc<[u8]>,
    },
    Stream {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        reader: Box<dyn Read + Send>,
        total: Option<u64>,
        progress: Arc<StreamCounters>,
    },
}

pub(crate) struct StreamCounters {
    pub received: AtomicU64,
    pub total: Option<u64>,
}

impl StreamCounters {
    pub fn new(total: Option<u64>) -> Self {
        Self {
            received: AtomicU64::new(0),
            total,
        }
    }

    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }
}

pub(crate) enum Completion {
    RasterLoaded {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        source: Option<Arc<[u8]>>,
        data: DecodedImage,
    },
    VectorLoaded {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        svg: String,
        size: Size,
    },
    Rasterized {
        name: String,
        asset: u64,
        version: u64,
        key: RasterKey,
        data: ImageData,
    },
    CachedDecoded {
        name: String,
        asset: u64,
        version: u64,
        data: DecodedImage,
    },
    Failed {
        name: String,
        asset: u64,
        version: u64,
        generation: Option<u64>,
        mode: LoadMode,
        message: String,
    },
}

pub(crate) struct JobMessage {
    pub job: Job,
    pub sender: Sender<Completion>,
    pub notify: Arc<Notifier>,
}

struct WorkerPool {
    queue: Mutex<VecDeque<JobMessage>>,
    cv: Condvar,
}

static WORKERS: OnceLock<&'static WorkerPool> = OnceLock::new();

fn workers() -> &'static WorkerPool {
    WORKERS.get_or_init(|| {
        let pool: &'static WorkerPool = Box::leak(Box::new(WorkerPool {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        }));
        let count = thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(2)
            .clamp(1, 4);
        for index in 0..count {
            thread::Builder::new()
                .name(format!("spes-image-worker-{index}"))
                .spawn(move || worker_loop(pool))
                .expect("the image worker thread starts");
        }
        pool
    })
}

pub(crate) fn submit(job: Job, sender: Sender<Completion>, notify: Arc<Notifier>) {
    let pool = workers();
    let mut queue = pool.queue.lock().expect("image queue lock is not poisoned");
    queue.push_back(JobMessage {
        job,
        sender,
        notify,
    });
    pool.cv.notify_one();
}

fn worker_loop(pool: &'static WorkerPool) {
    loop {
        let message = {
            let mut queue = pool.queue.lock().expect("image queue lock is not poisoned");
            loop {
                if let Some(message) = queue.pop_front() {
                    break message;
                }
                queue = pool
                    .cv
                    .wait(queue)
                    .expect("image queue lock is not poisoned");
            }
        };
        let completion = execute(message.job);
        if message.sender.send(completion).is_ok() {
            message.notify.notify();
        }
    }
}

fn execute(job: Job) -> Completion {
    match job {
        Job::DecodeRaster {
            name,
            asset,
            version,
            generation,
            mode,
            bytes,
        } => match decode_encoded(&bytes) {
            Ok(data) => Completion::RasterLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                source: None,
                data,
            },
            Err(message) => Completion::Failed {
                name,
                asset,
                version,
                generation,
                mode,
                message,
            },
        },
        Job::ParseVector {
            name,
            asset,
            version,
            generation,
            mode,
            svg,
        } => match parse_svg_result(&svg) {
            Ok(size) => Completion::VectorLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                svg,
                size,
            },
            Err(message) => Completion::Failed {
                name,
                asset,
                version,
                generation,
                mode,
                message,
            },
        },
        Job::LoadPath {
            name,
            asset,
            version,
            generation,
            mode,
            path,
        } => match read_path(&path) {
            Ok(PathContent::Raster(bytes, data)) => Completion::RasterLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                source: Some(bytes),
                data,
            },
            Ok(PathContent::Vector(svg, size)) => Completion::VectorLoaded {
                name,
                asset,
                version,
                generation,
                mode,
                svg,
                size,
            },
            Err(message) => Completion::Failed {
                name,
                asset,
                version,
                generation,
                mode,
                message,
            },
        },
        Job::RasterizeVector {
            name,
            asset,
            version,
            key,
            svg,
        } => match rasterize_svg_result(&svg, key.width, key.height) {
            Ok(data) => Completion::Rasterized {
                name,
                asset,
                version,
                key,
                data,
            },
            Err(message) => Completion::Failed {
                name,
                asset,
                version,
                generation: None,
                mode: LoadMode::Initial,
                message,
            },
        },
        Job::DecodeCached {
            name,
            asset,
            version,
            bytes,
        } => match decode_encoded(&bytes) {
            Ok(data) => Completion::CachedDecoded {
                name,
                asset,
                version,
                data,
            },
            Err(message) => Completion::Failed {
                name,
                asset,
                version,
                generation: None,
                mode: LoadMode::Initial,
                message,
            },
        },
        Job::Stream {
            name,
            asset,
            version,
            generation,
            mode,
            mut reader,
            total,
            progress,
        } => {
            let mut bytes = Vec::new();
            let mut buffer = vec![0u8; STREAM_CHUNK];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        bytes.extend_from_slice(&buffer[..count]);
                        progress.received.fetch_add(count as u64, Ordering::Relaxed);
                        if let Some(total) = total
                            && progress.received() > total
                        {
                            return Completion::Failed {
                                name,
                                asset,
                                version,
                                generation,
                                mode,
                                message: format!("image stream exceeded declared length {total}"),
                            };
                        }
                    }
                    Err(error) => {
                        return Completion::Failed {
                            name,
                            asset,
                            version,
                            generation,
                            mode,
                            message: format!("image stream read failed: {error}"),
                        };
                    }
                }
            }
            let source: Arc<[u8]> = Arc::from(bytes);
            match decode_encoded(&source) {
                Ok(data) => Completion::RasterLoaded {
                    name,
                    asset,
                    version,
                    generation,
                    mode,
                    source: Some(source),
                    data,
                },
                Err(message) => Completion::Failed {
                    name,
                    asset,
                    version,
                    generation,
                    mode,
                    message,
                },
            }
        }
    }
}

enum PathContent {
    Raster(Arc<[u8]>, DecodedImage),
    Vector(String, Size),
}

fn read_path(path: &Path) -> Result<PathContent, String> {
    let bytes = fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    let svg = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
    if svg {
        let text = String::from_utf8(bytes)
            .map_err(|error| format!("{} is not valid UTF-8 SVG: {error}", path.display()))?;
        let size = parse_svg_result(&text)?;
        return Ok(PathContent::Vector(text, size));
    }
    let source: Arc<[u8]> = Arc::from(bytes);
    let data = decode_encoded(&source)?;
    Ok(PathContent::Raster(source, data))
}

fn decode_encoded(bytes: &[u8]) -> Result<DecodedImage, String> {
    let format = image::guess_format(bytes).map_err(|error| format!("decode failed: {error}"))?;
    match format {
        image::ImageFormat::Gif => decode_gif(bytes),
        image::ImageFormat::Png => decode_png(bytes),
        _ => decode_static(bytes),
    }
}

fn decode_static(bytes: &[u8]) -> Result<DecodedImage, String> {
    let decoded =
        image::load_from_memory(bytes).map_err(|error| format!("decode failed: {error}"))?;
    let rgba = decoded.to_rgba8();
    Ok(DecodedImage::Static(ImageData::new(
        rgba.width(),
        rgba.height(),
        rgba.into_raw(),
    )))
}

fn decode_gif(bytes: &[u8]) -> Result<DecodedImage, String> {
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;
    let decoder =
        GifDecoder::new(Cursor::new(bytes)).map_err(|error| format!("decode failed: {error}"))?;
    let loop_count = loop_count(decoder.loop_count());
    let frames = decoder
        .into_frames()
        .collect_frames()
        .map_err(|error| format!("decode failed: {error}"))?;
    if frames.len() <= 1 {
        return frames
            .into_iter()
            .next()
            .map(|frame| DecodedImage::Static(frame_data(frame)))
            .ok_or_else(|| "decode failed: the GIF carries no frames".to_string());
    }
    animated(frames, loop_count)
}

fn decode_png(bytes: &[u8]) -> Result<DecodedImage, String> {
    use image::AnimationDecoder;
    use image::codecs::png::PngDecoder;
    let decoder =
        PngDecoder::new(Cursor::new(bytes)).map_err(|error| format!("decode failed: {error}"))?;
    let is_animated = decoder
        .is_apng()
        .map_err(|error| format!("decode failed: {error}"))?;
    if !is_animated {
        return decode_static(bytes);
    }
    let decoder = decoder
        .apng()
        .map_err(|error| format!("decode failed: {error}"))?;
    let loop_count = loop_count(decoder.loop_count());
    let frames = decoder
        .into_frames()
        .collect_frames()
        .map_err(|error| format!("decode failed: {error}"))?;
    if frames.len() <= 1 {
        return frames
            .into_iter()
            .next()
            .map(|frame| DecodedImage::Static(frame_data(frame)))
            .ok_or_else(|| "decode failed: the APNG carries no frames".to_string());
    }
    animated(frames, loop_count)
}

fn loop_count(loop_count: image::metadata::LoopCount) -> Option<u32> {
    match loop_count {
        image::metadata::LoopCount::Infinite => None,
        image::metadata::LoopCount::Finite(count) => Some(count.get()),
    }
}

fn frame_data(frame: image::Frame) -> ImageData {
    let buffer = frame.into_buffer();
    ImageData::new(buffer.width(), buffer.height(), buffer.into_raw())
}

fn animated(frames: Vec<image::Frame>, loop_count: Option<u32>) -> Result<DecodedImage, String> {
    let mut delay_ms = Vec::with_capacity(frames.len());
    let mut data = Vec::with_capacity(frames.len());
    for frame in frames {
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay = if denominator == 0 {
            1.0
        } else {
            (numerator as f32 / denominator as f32).max(1.0)
        };
        let buffer = frame.into_buffer();
        data.push(ImageData::new(
            buffer.width(),
            buffer.height(),
            buffer.into_raw(),
        ));
        delay_ms.push(delay);
    }
    let first = &data[0];
    for frame in &data[1..] {
        if frame.width() != first.width() || frame.height() != first.height() {
            return Err("decode failed: animation frames have different dimensions".to_string());
        }
    }
    Ok(DecodedImage::Animated {
        frames: data,
        timing: AnimationTiming::new(delay_ms, loop_count),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    modified: Option<SystemTime>,
    len: u64,
}

impl FileFingerprint {
    pub fn read(path: &Path) -> Result<Self, String> {
        let metadata = fs::metadata(path)
            .map_err(|error| format!("reading {} metadata: {error}", path.display()))?;
        Ok(Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
        })
    }
}

pub struct WatchEntry {
    pub name: String,
    pub asset: u64,
    pub path: PathBuf,
    pub fingerprint: FileFingerprint,
    pub generation: Arc<AtomicU64>,
}

struct WatchShared {
    entries: Mutex<Vec<WatchEntry>>,
    cv: Condvar,
    stop: AtomicBool,
    sender: Sender<Completion>,
    notify: Arc<Notifier>,
}

pub struct WatchThread {
    shared: Arc<WatchShared>,
    handle: Option<JoinHandle<()>>,
}

impl WatchThread {
    pub fn spawn(sender: Sender<Completion>, notify: Arc<Notifier>) -> Self {
        let shared = Arc::new(WatchShared {
            entries: Mutex::new(Vec::new()),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            sender,
            notify,
        });
        let watcher = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("spes-image-watch".to_string())
            .spawn(move || watch_loop(&watcher))
            .expect("the image watcher thread starts");
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn add(&self, entry: WatchEntry) {
        let mut entries = self
            .shared
            .entries
            .lock()
            .expect("watch lock is not poisoned");
        entries.retain(|existing| existing.name != entry.name && existing.asset != entry.asset);
        entries.push(entry);
        self.shared.cv.notify_all();
    }

    pub fn remove(&self, name: &str) {
        let mut entries = self
            .shared
            .entries
            .lock()
            .expect("watch lock is not poisoned");
        entries.retain(|entry| entry.name != name);
        self.shared.cv.notify_all();
    }

    pub fn trigger(&self, name: &str) -> bool {
        let mut entries = self
            .shared
            .entries
            .lock()
            .expect("watch lock is not poisoned");
        let Some(entry) = entries.iter_mut().find(|entry| entry.name == name) else {
            return false;
        };
        if let Ok(fingerprint) = FileFingerprint::read(&entry.path) {
            entry.fingerprint = fingerprint;
        }
        let generation = entry.generation.fetch_add(1, Ordering::SeqCst) + 1;
        submit(
            Job::LoadPath {
                name: entry.name.clone(),
                asset: entry.asset,
                version: 0,
                generation: Some(generation),
                mode: LoadMode::Reload,
                path: entry.path.clone(),
            },
            self.shared.sender.clone(),
            Arc::clone(&self.shared.notify),
        );
        true
    }
}

impl Drop for WatchThread {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.cv.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn watch_loop(shared: &WatchShared) {
    let mut entries = shared.entries.lock().expect("watch lock is not poisoned");
    loop {
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        if entries.is_empty() {
            entries = shared.cv.wait(entries).expect("watch lock is not poisoned");
            continue;
        }
        let timeout = std::time::Duration::from_millis(WATCH_INTERVAL_MS);
        let (guard, _) = shared
            .cv
            .wait_timeout(entries, timeout)
            .expect("watch lock is not poisoned");
        entries = guard;
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        for entry in entries.iter_mut() {
            match FileFingerprint::read(&entry.path) {
                Ok(fingerprint) => {
                    if fingerprint != entry.fingerprint {
                        entry.fingerprint = fingerprint;
                        let generation = entry.generation.fetch_add(1, Ordering::SeqCst) + 1;
                        submit(
                            Job::LoadPath {
                                name: entry.name.clone(),
                                asset: entry.asset,
                                version: 0,
                                generation: Some(generation),
                                mode: LoadMode::Reload,
                                path: entry.path.clone(),
                            },
                            shared.sender.clone(),
                            Arc::clone(&shared.notify),
                        );
                    }
                }
                Err(message) => {
                    let _ = shared.sender.send(Completion::Failed {
                        name: entry.name.clone(),
                        asset: entry.asset,
                        version: 0,
                        generation: Some(entry.generation.load(Ordering::SeqCst)),
                        mode: LoadMode::Reload,
                        message,
                    });
                    shared.notify.notify();
                }
            }
        }
    }
}
