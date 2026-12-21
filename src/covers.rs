use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use ureq::Agent;

const DAT_BASE_URL: &str =
    "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro";
const THUMBNAILS_BASE_URL: &str = "https://raw.githubusercontent.com/libretro-thumbnails";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const OFFLINE_PAUSE: Duration = Duration::from_secs(30);
const CACHE_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);

const MAX_DAT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 96 * 1024 * 1024;
const MAX_LINK_BYTES: usize = 512;
const MAX_LINK_HOPS: usize = 3;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const COVER_SIDE: u32 = 256;
const SCREEN_SIDE: u32 = 45;
const DITHER_STRENGTH: f32 = 0.35;

const SCREEN_PALETTE: [[u8; 3]; 4] = [
    [0x1F, 0x3B, 0x2D],
    [0x3F, 0x6E, 0x4C],
    [0x6E, 0xAA, 0x78],
    [0xB9, 0xDF, 0xA6],
];

const BAYER_MATRIX: [[u8; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

const NEUTRAL_ACCENT: [u8; 3] = [0x4F, 0x59, 0x63];

const BACKDROP_WIDTH: u32 = 160;
const BACKDROP_HEIGHT: u32 = 144;
const BACKDROP_BRIGHTNESS: [f32; 4] = [0.52, 0.68, 0.84, 1.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum System {
    GameBoy,
    GameBoyColor,
}

impl System {
    const ALL: [System; 2] = [System::GameBoy, System::GameBoyColor];

    fn dat_name(self) -> &'static str {
        match self {
            System::GameBoy => "Nintendo - Game Boy.dat",
            System::GameBoyColor => "Nintendo - Game Boy Color.dat",
        }
    }

    fn thumbnails_repo(self) -> &'static str {
        match self {
            System::GameBoy => "Nintendo_-_Game_Boy",
            System::GameBoyColor => "Nintendo_-_Game_Boy_Color",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ImageKind {
    Boxart,
    Snapshot,
}

impl ImageKind {
    fn remote_folder(self) -> &'static str {
        match self {
            ImageKind::Boxart => "Named_Boxarts",
            ImageKind::Snapshot => "Named_Snaps",
        }
    }

    fn cache_folder(self) -> &'static str {
        match self {
            ImageKind::Boxart => "covers",
            ImageKind::Snapshot => "snapshots",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct GameRecord {
    system: System,
    name: String,
}

type GameDatabase = HashMap<u32, GameRecord>;

pub struct Artwork {
    pub cover: SharedPixelBuffer<Rgba8Pixel>,
    pub screen: SharedPixelBuffer<Rgba8Pixel>,
    pub accent: [u8; 3],
}

pub struct CoverResult {
    pub title: Option<String>,
    pub artwork: Option<Artwork>,
    pub settled: bool,
}

pub enum CoverUpdate {
    Cover(CoverResult),
    Backdrop(SharedPixelBuffer<Rgba8Pixel>),
}

struct BackdropJob {
    crc: u32,
    record: GameRecord,
    accent: [u8; 3],
}

pub struct CoverLoader {
    requests: Sender<Vec<u32>>,
}

impl CoverLoader {
    pub fn spawn(cache_dir: PathBuf, report: impl Fn(u32, CoverUpdate) + Send + 'static) -> Self {
        let (requests, receiver) = mpsc::channel();
        thread::spawn(move || run_worker(CoverSource::new(cache_dir), receiver, report));
        Self { requests }
    }

    pub fn request(&self, crcs_by_priority: Vec<u32>) {
        if self.requests.send(crcs_by_priority).is_err() {
            eprintln!("Warning: the cover loader is not running");
        }
    }
}

fn run_worker(
    mut source: CoverSource,
    receiver: Receiver<Vec<u32>>,
    report: impl Fn(u32, CoverUpdate),
) {
    let mut postponed = Vec::new();

    while let Ok(request) = receiver.recv() {
        let mut covers = VecDeque::from(request);
        let mut backdrops = VecDeque::from(std::mem::take(&mut postponed));

        loop {
            if let Some(newer_request) = receiver.try_iter().last() {
                covers = VecDeque::from(newer_request);
            }

            if let Some(crc) = covers.pop_front() {
                let (result, backdrop_job) = source.find(crc);
                if !result.settled {
                    covers.clear();
                }
                report(crc, CoverUpdate::Cover(result));
                backdrops.extend(backdrop_job);
            } else if let Some(job) = backdrops.pop_front() {
                match source.find_backdrop(&job) {
                    Ok(Some(backdrop)) => report(job.crc, CoverUpdate::Backdrop(backdrop)),
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!(
                            "Warning: could not download the snapshot of {}: {e}",
                            job.record.name
                        );
                        postponed.push(job);
                    }
                }
            } else {
                break;
            }
        }
    }
}

struct CoverSource {
    agent: Agent,
    cache_dir: PathBuf,
    database: Option<GameDatabase>,
    offline_until: Cell<Option<Instant>>,
}

impl CoverSource {
    fn new(cache_dir: PathBuf) -> Self {
        let agent = Agent::config_builder()
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(REQUEST_TIMEOUT))
            .https_only(true)
            .build()
            .into();

        Self {
            agent,
            cache_dir,
            database: None,
            offline_until: Cell::new(None),
        }
    }

    fn while_online<T>(
        &self,
        request: impl FnOnce(&Agent) -> Result<T, String>,
    ) -> Result<T, String> {
        let is_paused = self
            .offline_until
            .get()
            .is_some_and(|retry_time| Instant::now() < retry_time);
        if is_paused {
            return Err("the network was not reachable a moment ago".to_string());
        }

        let result = request(&self.agent);
        if result.is_err() {
            self.offline_until.set(Some(Instant::now() + OFFLINE_PAUSE));
        }
        result
    }

    fn find(&mut self, crc: u32) -> (CoverResult, Option<BackdropJob>) {
        let mut result = CoverResult {
            title: None,
            artwork: None,
            settled: true,
        };

        let record = match self.find_record(crc) {
            Ok(Some(record)) => record,
            Ok(None) => return (result, None),
            Err(e) => {
                eprintln!("Warning: could not load the game database: {e}");
                result.settled = false;
                return (result, None);
            }
        };

        result.title = Some(display_title(&record.name));
        match self.find_image(crc, &record, ImageKind::Boxart, decode_artwork) {
            Ok(artwork) => result.artwork = artwork,
            Err(e) => {
                eprintln!("Warning: could not download the cover of {}: {e}", record.name);
                result.settled = false;
            }
        }

        let backdrop_job = result.artwork.as_ref().map(|artwork| BackdropJob {
            crc,
            record,
            accent: artwork.accent,
        });
        (result, backdrop_job)
    }

    fn find_backdrop(
        &self,
        job: &BackdropJob,
    ) -> Result<Option<SharedPixelBuffer<Rgba8Pixel>>, String> {
        self.find_image(job.crc, &job.record, ImageKind::Snapshot, |bytes| {
            decode_backdrop(bytes, job.accent)
        })
    }

    fn find_record(&mut self, crc: u32) -> Result<Option<GameRecord>, String> {
        if self.database.is_none() {
            self.database = Some(self.load_database()?);
        }
        Ok(self
            .database
            .as_ref()
            .and_then(|database| database.get(&crc))
            .cloned())
    }

    fn load_database(&self) -> Result<GameDatabase, String> {
        let mut database = GameDatabase::new();
        for system in System::ALL {
            database.extend(parse_dat(&self.load_dat(system)?, system));
        }
        Ok(database)
    }

    fn load_dat(&self, system: System) -> Result<String, String> {
        let path = self.cache_dir.join(system.dat_name());
        if is_fresh(&path) {
            if let Ok(content) = fs::read_to_string(&path) {
                return Ok(content);
            }
        }

        let url = format!("{DAT_BASE_URL}/{}", percent_encode(system.dat_name()));
        let downloaded = self
            .while_online(|agent| download(agent, &url, MAX_DAT_BYTES))
            .and_then(|bytes| bytes.ok_or_else(|| format!("{url} not found")))
            .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()));

        match downloaded {
            Ok(content) => {
                store(&path, content.as_bytes());
                Ok(content)
            }
            Err(e) => fs::read_to_string(&path).map_err(|_| e),
        }
    }

    fn find_image<T>(
        &self,
        crc: u32,
        record: &GameRecord,
        kind: ImageKind,
        decode: impl Fn(&[u8]) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let cache_dir = self.cache_dir.join(kind.cache_folder());
        let image_path = cache_dir.join(format!("{crc:08X}.png"));
        let missing_path = cache_dir.join(format!("{crc:08X}.missing"));

        if let Ok(bytes) = fs::read(&image_path) {
            if let Ok(image) = decode(&bytes) {
                return Ok(Some(image));
            }
        }
        if is_fresh(&missing_path) {
            return Ok(None);
        }

        let Some(bytes) = self.while_online(|agent| download_image(agent, record, kind))? else {
            store(&missing_path, &[]);
            return Ok(None);
        };

        match decode(&bytes) {
            Ok(image) => {
                store(&image_path, &bytes);
                Ok(Some(image))
            }
            Err(e) => {
                eprintln!("Warning: invalid {kind:?} image for {}: {e}", record.name);
                store(&missing_path, &[]);
                Ok(None)
            }
        }
    }
}

fn is_fresh(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            modified
                .elapsed()
                .map_or(true, |elapsed| elapsed < CACHE_LIFETIME)
        })
}

fn store(path: &Path, bytes: &[u8]) {
    let partial_path = path.with_extension("partial");
    let result = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|_| fs::write(&partial_path, bytes))
        .and_then(|_| fs::rename(&partial_path, path));

    if let Err(e) = result {
        eprintln!("Warning: could not write {}: {e}", path.display());
    }
}

fn download(agent: &Agent, url: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, String> {
    let mut response = match agent.get(url).call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };

    response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_vec()
        .map(Some)
        .map_err(|e| e.to_string())
}

fn download_image(
    agent: &Agent,
    record: &GameRecord,
    kind: ImageKind,
) -> Result<Option<Vec<u8>>, String> {
    for name in image_names(&record.name) {
        let mut file_name = format!("{}.png", thumbnail_name(&name));

        for _ in 0..=MAX_LINK_HOPS {
            let url = image_url(record.system, kind, &file_name);
            let Some(bytes) = download(agent, &url, MAX_IMAGE_BYTES)? else {
                break;
            };
            if bytes.starts_with(PNG_SIGNATURE) {
                return Ok(Some(bytes));
            }
            let Some(target) = link_target(&bytes) else {
                break;
            };
            file_name = target;
        }
    }
    Ok(None)
}

fn parse_dat(content: &str, system: System) -> GameDatabase {
    let mut database = GameDatabase::new();
    let mut current_name = None;

    for line in content.lines().map(str::trim) {
        if line.starts_with("game (") {
            current_name = None;
        } else if line.starts_with("name ") {
            current_name = quoted_value(line).map(|(name, _)| name);
        } else if line.starts_with("rom (") {
            let crc = quoted_value(line).and_then(|(_, attributes)| parse_crc(attributes));
            if let (Some(name), Some(crc)) = (current_name, crc) {
                database.insert(
                    crc,
                    GameRecord {
                        system,
                        name: name.to_string(),
                    },
                );
            }
        }
    }
    database
}

fn quoted_value(line: &str) -> Option<(&str, &str)> {
    let (_, after_opening) = line.split_once('"')?;
    after_opening.split_once('"')
}

fn parse_crc(attributes: &str) -> Option<u32> {
    attributes
        .split_whitespace()
        .skip_while(|token| *token != "crc")
        .nth(1)
        .and_then(|crc| u32::from_str_radix(crc, 16).ok())
}

fn display_title(name: &str) -> String {
    let base = name.split(" (").next().unwrap_or(name);
    match base.split_once(", The") {
        Some((before, after)) if after.is_empty() || after.starts_with(" - ") => {
            format!("The {before}{after}")
        }
        _ => base.to_string(),
    }
}

fn image_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    if let Some((before, revision)) = name.split_once(" (Rev ") {
        if let Some((_, after)) = revision.split_once(')') {
            names.push(format!("{before}{after}"));
        }
    }
    names
}

fn thumbnail_name(name: &str) -> String {
    name.chars()
        .map(|c| if "&*/:`<>?\\|\"".contains(c) { '_' } else { c })
        .collect()
}

fn image_url(system: System, kind: ImageKind, file_name: &str) -> String {
    format!(
        "{THUMBNAILS_BASE_URL}/{}/master/{}/{}",
        system.thumbnails_repo(),
        kind.remote_folder(),
        percent_encode(file_name)
    )
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn link_target(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_LINK_BYTES {
        return None;
    }
    let target = std::str::from_utf8(bytes).ok()?.trim();
    let is_plain_file_name = target.ends_with(".png")
        && !target.starts_with('.')
        && !target.contains(['/', '\\', ':'])
        && !target.chars().any(char::is_control);

    is_plain_file_name.then(|| target.to_string())
}

fn decode_png(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);

    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    reader.limits(limits);
    reader.decode().map_err(|e| e.to_string())
}

fn decode_artwork(bytes: &[u8]) -> Result<Artwork, String> {
    let cover = decode_png(bytes)?
        .resize_to_fill(COVER_SIDE, COVER_SIDE, FilterType::Lanczos3)
        .to_rgba8();
    let miniature = imageops::resize(&cover, SCREEN_SIDE, SCREEN_SIDE, FilterType::Lanczos3);

    Ok(Artwork {
        accent: dominant_accent(&cover),
        screen: to_pixel_buffer(&to_screen_shades(&miniature)),
        cover: to_pixel_buffer(&cover),
    })
}

fn decode_backdrop(
    bytes: &[u8],
    accent: [u8; 3],
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let snapshot = decode_png(bytes)?
        .resize_to_fill(BACKDROP_WIDTH, BACKDROP_HEIGHT, FilterType::Nearest)
        .to_rgba8();
    Ok(to_pixel_buffer(&to_accent_shades(&snapshot, accent)))
}

fn to_accent_shades(image: &RgbaImage, accent: [u8; 3]) -> RgbaImage {
    let levels = BACKDROP_BRIGHTNESS.len();
    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let level = (luma(image.get_pixel(x, y)) / 256.0 * levels as f32) as usize;
        let brightness = BACKDROP_BRIGHTNESS[level.min(levels - 1)];
        let [r, g, b] = accent.map(|channel| (f32::from(channel) * brightness).round() as u8);
        image::Rgba([r, g, b, 0xFF])
    })
}

fn luma(pixel: &image::Rgba<u8>) -> f32 {
    let [r, g, b, _] = pixel.0.map(f32::from);
    0.299 * r + 0.587 * g + 0.114 * b
}

fn to_pixel_buffer(image: &RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(image.as_raw(), image.width(), image.height())
}

fn to_screen_shades(image: &RgbaImage) -> RgbaImage {
    let mut sorted: Vec<f32> = image.pixels().map(luma).collect();
    sorted.sort_by(f32::total_cmp);
    let darkest = sorted.get(sorted.len() / 20).copied().unwrap_or(0.0);
    let brightest = sorted
        .get(sorted.len() * 19 / 20)
        .copied()
        .unwrap_or(255.0);
    let range = (brightest - darkest).max(1.0);

    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let level = ((luma(image.get_pixel(x, y)) - darkest) / range).clamp(0.0, 1.0);
        let threshold = (f32::from(BAYER_MATRIX[y as usize % 4][x as usize % 4]) + 0.5) / 16.0;
        let rounding = 0.5 + (threshold - 0.5) * DITHER_STRENGTH;
        let shade = ((level * 3.0 + rounding) as usize).min(SCREEN_PALETTE.len() - 1);
        let [r, g, b] = SCREEN_PALETTE[shade];
        image::Rgba([r, g, b, 0xFF])
    })
}

#[derive(Clone, Copy, Default)]
struct HueBin {
    weight: f32,
    saturation: f32,
    lightness: f32,
}

fn dominant_accent(image: &RgbaImage) -> [u8; 3] {
    const HUE_BINS: usize = 24;
    const MIN_COLORFUL_SHARE: f32 = 0.02;

    let mut bins = [HueBin::default(); HUE_BINS];
    for pixel in image.pixels() {
        let [r, g, b, _] = pixel.0;
        let (hue, saturation, lightness) = rgb_to_hsl([r, g, b]);
        if saturation < 0.2 || !(0.12..=0.9).contains(&lightness) {
            continue;
        }
        let bin = &mut bins[(hue * HUE_BINS as f32) as usize % HUE_BINS];
        bin.weight += saturation;
        bin.saturation += saturation * saturation;
        bin.lightness += saturation * lightness;
    }

    let strongest = bins
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.weight.total_cmp(&b.weight));

    match strongest {
        Some((index, bin))
            if bin.weight > MIN_COLORFUL_SHARE * (image.width() * image.height()) as f32 =>
        {
            hsl_to_rgb(
                (index as f32 + 0.5) / HUE_BINS as f32,
                (bin.saturation / bin.weight).clamp(0.25, 0.5),
                (bin.lightness / bin.weight).clamp(0.32, 0.42),
            )
        }
        _ => NEUTRAL_ACCENT,
    }
}

fn rgb_to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|channel| f32::from(channel) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = max - min;
    let lightness = (max + min) / 2.0;

    if chroma <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }

    let saturation = chroma / (1.0 - (2.0 * lightness - 1.0).abs());
    let sextant = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (sextant / 6.0, saturation, lightness)
}

fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [u8; 3] {
    let amplitude = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|offset| {
        let position = (offset + hue * 12.0) % 12.0;
        let channel = lightness - amplitude * (position - 3.0).min(9.0 - position).clamp(-1.0, 1.0);
        (channel * 255.0).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DAT: &str = r#"clrmamepro (
	name "Nintendo - Game Boy"
	version "2026.01.01"
)

game (
	name "Sample Quest, The - First Steps (World) (Rev 1)"
	region "World"
	rom ( name "Sample Quest, The - First Steps (World) (Rev 1).gb" size 65536 crc 00ABCDEF md5 0123 sha1 4567 serial "SMPL" )
)
game (
	name "Cats & Dogs (Europe)"
	rom ( name "Cats & Dogs crc FFFFFFFF (Europe).gb" size 32768 crc 1234abcd md5 89AB )
)
"#;

    fn encode_png(image: &RgbaImage) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn dat_is_indexed_by_crc() {
        let database = parse_dat(SAMPLE_DAT, System::GameBoy);

        assert_eq!(database.len(), 2);
        assert_eq!(
            database[&0x00AB_CDEF].name,
            "Sample Quest, The - First Steps (World) (Rev 1)"
        );
        assert_eq!(database[&0x1234_ABCD].name, "Cats & Dogs (Europe)");
        assert_eq!(database[&0x1234_ABCD].system, System::GameBoy);
    }

    #[test]
    fn malformed_dat_lines_are_skipped() {
        let content = "game (\nname \"Broken\nrom ( name \"a.gb\" size 1 crc )\n)\nrom (";
        assert!(parse_dat(content, System::GameBoy).is_empty());
    }

    #[test]
    fn titles_are_readable() {
        assert_eq!(
            display_title("Sample Quest, The - First Steps (World) (Rev 1)"),
            "The Sample Quest - First Steps"
        );
        assert_eq!(display_title("Sample, Theory (USA)"), "Sample, Theory");
        assert_eq!(display_title("Plain"), "Plain");
    }

    #[test]
    fn revision_is_dropped_only_as_a_fallback() {
        assert_eq!(
            image_names("Sample (World) (Rev 1) (Beta)"),
            ["Sample (World) (Rev 1) (Beta)", "Sample (World) (Beta)"]
        );
        assert_eq!(image_names("Sample (World)"), ["Sample (World)"]);
    }

    #[test]
    fn image_urls_are_sanitized_and_encoded() {
        let file_name = format!("{}.png", thumbnail_name("Cats & Dogs: 100% (Europe)"));
        assert_eq!(
            image_url(System::GameBoyColor, ImageKind::Boxart, &file_name),
            format!(
                "{THUMBNAILS_BASE_URL}/Nintendo_-_Game_Boy_Color/master/Named_Boxarts/Cats%20_%20Dogs_%20100%25%20%28Europe%29.png"
            )
        );
        assert_eq!(
            image_url(System::GameBoy, ImageKind::Snapshot, "Sample.png"),
            format!("{THUMBNAILS_BASE_URL}/Nintendo_-_Game_Boy/master/Named_Snaps/Sample.png")
        );
    }

    #[test]
    fn only_plain_file_names_are_followed() {
        assert_eq!(
            link_target(b"Sample (World).png\n"),
            Some("Sample (World).png".to_string())
        );
        for rejected in [
            "../secret.png",
            "..\\secret.png",
            "/etc/secret.png",
            "C:secret.png",
            ".png",
            "two\nlines.png",
            "page.html",
            "",
        ] {
            assert_eq!(link_target(rejected.as_bytes()), None, "{rejected:?}");
        }
        assert_eq!(link_target(&[0xFF; 20]), None);
        assert_eq!(link_target(&[b'a'; MAX_LINK_BYTES + 1]), None);
    }

    #[test]
    fn artwork_has_the_expected_sizes_and_shades() {
        let gradient = RgbaImage::from_fn(90, 60, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 4) as u8, 40, 255])
        });
        let artwork = decode_artwork(&encode_png(&gradient)).unwrap();

        assert_eq!(artwork.cover.width(), COVER_SIDE);
        assert_eq!(artwork.cover.height(), COVER_SIDE);
        assert_eq!(artwork.screen.width(), SCREEN_SIDE);
        assert_eq!(artwork.screen.height(), SCREEN_SIDE);

        for shade in SCREEN_PALETTE {
            assert!(
                artwork
                    .screen
                    .as_slice()
                    .iter()
                    .any(|pixel| [pixel.r, pixel.g, pixel.b] == shade)
            );
        }
        assert!(
            artwork
                .screen
                .as_slice()
                .iter()
                .all(|pixel| SCREEN_PALETTE.contains(&[pixel.r, pixel.g, pixel.b]))
        );
    }

    #[test]
    fn backdrop_uses_only_shades_of_the_accent() {
        let accent = [100, 50, 20];
        let snapshot = RgbaImage::from_fn(160, 144, |x, _| {
            let level = (x * 255 / 159) as u8;
            image::Rgba([level, level, level, 255])
        });
        let backdrop = decode_backdrop(&encode_png(&snapshot), accent).unwrap();

        assert_eq!((backdrop.width(), backdrop.height()), (160, 144));
        let mut shades: Vec<[u8; 3]> = backdrop
            .as_slice()
            .iter()
            .map(|pixel| [pixel.r, pixel.g, pixel.b])
            .collect();
        shades.sort();
        shades.dedup();
        assert_eq!(
            shades,
            [[52, 26, 10], [68, 34, 14], [84, 42, 17], [100, 50, 20]]
        );
    }

    #[test]
    fn covers_work_when_snapshots_are_not_reachable() {
        const CRC: u32 = 0x00AB_CDEF;
        let cache_dir =
            std::env::temp_dir().join(format!("gb_emulator_covers_{}", std::process::id()));
        let cover = RgbaImage::from_pixel(32, 32, image::Rgba([200, 40, 40, 255]));
        store(
            &cache_dir.join("covers").join(format!("{CRC:08X}.png")),
            &encode_png(&cover),
        );

        let mut source = CoverSource::new(cache_dir.clone());
        source.database = Some(parse_dat(SAMPLE_DAT, System::GameBoy));
        source.offline_until.set(Some(Instant::now() + OFFLINE_PAUSE));

        let (result, backdrop_job) = source.find(CRC);
        assert!(result.settled);
        assert!(result.artwork.is_some());
        assert_eq!(
            result.title.as_deref(),
            Some("The Sample Quest - First Steps")
        );
        assert!(source.find_backdrop(&backdrop_job.unwrap()).is_err());

        let (missing_cover, no_job) = source.find(0x1234_ABCD);
        assert!(!missing_cover.settled);
        assert!(no_job.is_none());
        fs::remove_dir_all(cache_dir).unwrap();
    }

    #[test]
    fn failed_requests_pause_the_downloads() {
        let source = CoverSource::new(PathBuf::new());

        assert_eq!(source.while_online(|_| Ok(1)), Ok(1));
        assert!(source.while_online(|_| Err::<(), _>("offline".to_string())).is_err());
        assert!(source.while_online(|_| Ok(2)).is_err());

        source.offline_until.set(Some(Instant::now()));
        assert_eq!(source.while_online(|_| Ok(3)), Ok(3));
    }

    #[test]
    fn invalid_images_are_rejected() {
        assert!(decode_artwork(b"not an image").is_err());
        assert!(decode_artwork(PNG_SIGNATURE).is_err());
        assert!(decode_backdrop(b"404: Not Found", NEUTRAL_ACCENT).is_err());
    }

    #[test]
    fn accent_follows_the_dominant_color() {
        let mostly_red = RgbaImage::from_fn(20, 20, |x, _| {
            if x < 15 {
                image::Rgba([220, 20, 20, 255])
            } else {
                image::Rgba([20, 20, 220, 255])
            }
        });
        let [r, g, b] = dominant_accent(&mostly_red);
        assert!(r > g && r > b);

        let gray = RgbaImage::from_pixel(20, 20, image::Rgba([128, 128, 128, 255]));
        assert_eq!(dominant_accent(&gray), NEUTRAL_ACCENT);
    }

    #[test]
    fn hsl_conversion_round_trips() {
        for rgb in [[220, 20, 20], [20, 200, 90], [40, 60, 250], [128, 128, 128]] {
            let (hue, saturation, lightness) = rgb_to_hsl(rgb);
            let converted = hsl_to_rgb(hue, saturation, lightness);
            for (expected, actual) in rgb.into_iter().zip(converted) {
                assert!(expected.abs_diff(actual) <= 1, "{rgb:?} {converted:?}");
            }
        }
    }
}
