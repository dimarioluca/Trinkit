use directories::ProjectDirs;
use gilrs::{Axis, Button, EventType, Gilrs};
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult};
use slint::{
    CloseRequestResponse, Color, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer,
    TimerMode, VecModel,
};
use std::cell::{Cell, RefCell};
use std::fs::read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use crate::cartridge::Cartridge;
use crate::covers::{CoverLoader, CoverResult, CoverUpdate};
use crate::emulator::{STICK_DEADZONE, map_gamepad_button};
use crate::icons;
use crate::joypad::JoypadKey;
use crate::launch_timeline;
use crate::settings::Settings;
use crate::sounds::{Effect, Sounds};

slint::include_modules!();

const APP_NAME: &str = "GB_Emulator";
const TICK_INTERVAL: Duration = Duration::from_millis(16);

const SELECT_FOLDER_TEXT: &str = "Select Folder";
const LOADING_TEXT: &str = "Loading...";
const NO_ROMS_TEXT: &str = "No ROMs Found";

struct RomFile {
    path: PathBuf,
    crc: u32,
    cover_settled: bool,
}

struct ScannedRom {
    path: PathBuf,
    crc: u32,
    title: String,
}

struct ScannedFolder {
    roms: Vec<ScannedRom>,
    errors: Vec<String>,
}

enum LauncherEvent {
    FolderScanned {
        folder: PathBuf,
        result: std::io::Result<ScannedFolder>,
        picked_by_user: bool,
    },
    CoverUpdated {
        crc: u32,
        update: CoverUpdate,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LauncherAction {
    PreviousRom,
    NextRom,
    Start,
    SelectFolder,
    ToggleCovers,
    ToggleSound,
}

fn action_for_button(button: Button) -> Option<LauncherAction> {
    match button {
        Button::West => Some(LauncherAction::ToggleCovers),
        _ => map_gamepad_button(button).and_then(action_for_key),
    }
}

fn action_for_key(key: JoypadKey) -> Option<LauncherAction> {
    match key {
        JoypadKey::Left => Some(LauncherAction::PreviousRom),
        JoypadKey::Right => Some(LauncherAction::NextRom),
        JoypadKey::A => Some(LauncherAction::Start),
        JoypadKey::Select => Some(LauncherAction::SelectFolder),
        JoypadKey::Start => Some(LauncherAction::ToggleSound),
        JoypadKey::Up | JoypadKey::Down | JoypadKey::B => None,
    }
}

#[derive(Default)]
struct StickTracker {
    last_action: Option<LauncherAction>,
}

impl StickTracker {
    fn update(&mut self, value: f32) -> Option<LauncherAction> {
        let action = if value > STICK_DEADZONE {
            Some(LauncherAction::NextRom)
        } else if value < -STICK_DEADZONE {
            Some(LauncherAction::PreviousRom)
        } else {
            None
        };

        if action == self.last_action {
            return None;
        }
        self.last_action = action;
        action
    }
}

#[derive(Default)]
struct GamepadUpdate {
    touched: bool,
    actions: Vec<LauncherAction>,
}

struct GamepadInput {
    gilrs: Option<Gilrs>,
    stick: StickTracker,
}

impl GamepadInput {
    fn new() -> Self {
        let gilrs = Gilrs::new()
            .inspect_err(|e| eprintln!("Warning: could not initialize gamepad subsystem: {e}"))
            .ok();
        Self {
            gilrs,
            stick: StickTracker::default(),
        }
    }

    fn poll(&mut self) -> GamepadUpdate {
        let mut update = GamepadUpdate::default();
        let Some(gilrs) = self.gilrs.as_mut() else {
            return update;
        };

        while let Some(event) = gilrs.next_event() {
            match event.event {
                EventType::ButtonPressed(button, _) => {
                    update.touched = true;
                    update.actions.extend(action_for_button(button));
                }
                EventType::AxisChanged(axis, value, _) => {
                    update.touched |= value.abs() > STICK_DEADZONE;
                    if matches!(axis, Axis::LeftStickX | Axis::DPadX) {
                        update.actions.extend(self.stick.update(value));
                    }
                }
                _ => {}
            }
        }
        update
    }
}

fn scan_roms(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut roms = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("gb") || ext.eq_ignore_ascii_case("gbc") {
                    roms.push(path);
                }
            }
        }
    }
    roms.sort();
    Ok(roms)
}

fn scan_folder(dir: &Path) -> std::io::Result<ScannedFolder> {
    let mut roms = Vec::new();
    let mut errors = Vec::new();

    for path in scan_roms(dir)? {
        match scan_rom(&path) {
            Ok(rom) => roms.push(rom),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    Ok(ScannedFolder { roms, errors })
}

fn scan_rom(path: &Path) -> Result<ScannedRom, String> {
    let rom_bytes = read(path).map_err(|e| e.to_string())?;
    let crc = crc32fast::hash(&rom_bytes);
    let cartridge = Cartridge::new(rom_bytes)?;

    let title = if cartridge.header.title.is_empty() {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        cartridge.header.title
    };

    Ok(ScannedRom {
        path: path.to_path_buf(),
        crc,
        title,
    })
}

fn covers_to_request(roms: &[RomFile], selected: usize) -> Vec<u32> {
    if selected >= roms.len() {
        return Vec::new();
    }

    let next = (selected + 1) % roms.len();
    let previous = (selected + roms.len() - 1) % roms.len();
    let mut crcs = Vec::new();
    for rom in [selected, next, previous].map(|index| &roms[index]) {
        if !rom.cover_settled && !crcs.contains(&rom.crc) {
            crcs.push(rom.crc);
        }
    }
    crcs
}

fn backdrop_pattern() -> Image {
    const CELLS: u32 = 16;
    const CELL_SIDE: u32 = 3;
    const TILE_SIDE: u32 = CELLS * CELL_SIDE;
    const MARK: Rgba8Pixel = Rgba8Pixel::new(0xFF, 0xFF, 0xFF, 0x16);

    let is_marked = |x: u32, y: u32| {
        [(4u32, 4u32), (12, 12)]
            .iter()
            .any(|(center_x, center_y)| x.abs_diff(*center_x) + y.abs_diff(*center_y) <= 1)
    };

    let mut tile = SharedPixelBuffer::<Rgba8Pixel>::new(TILE_SIDE, TILE_SIDE);
    for (index, pixel) in tile.make_mut_slice().iter_mut().enumerate() {
        let x = index as u32 % TILE_SIDE / CELL_SIDE;
        let y = index as u32 / TILE_SIDE / CELL_SIDE;
        if is_marked(x, y) {
            *pixel = MARK;
        }
    }
    Image::from_rgba8(tile)
}

struct Launcher {
    ui: slint::Weak<LauncherWindow>,
    games: Rc<VecModel<GameEntry>>,
    roms: RefCell<Vec<RomFile>>,
    settings: RefCell<Settings>,
    settings_path: PathBuf,
    covers: CoverLoader,
    sounds: Sounds,
    music_active: Cell<bool>,
    pending_launch: RefCell<Option<PathBuf>>,
    events: Sender<LauncherEvent>,
}

impl Launcher {
    fn new(ui: &LauncherWindow, events: Sender<LauncherEvent>) -> Self {
        let (settings_path, cache_dir) = match ProjectDirs::from("", "", APP_NAME) {
            Some(dirs) => (
                dirs.config_dir().join("settings.json"),
                dirs.cache_dir().to_path_buf(),
            ),
            None => {
                let fallback_dir = std::env::temp_dir().join(APP_NAME);
                (fallback_dir.join("settings.json"), fallback_dir)
            }
        };

        let cover_events = events.clone();
        let covers = CoverLoader::spawn(cache_dir, move |crc, update| {
            cover_events
                .send(LauncherEvent::CoverUpdated { crc, update })
                .ok();
        });

        let settings = Settings::load(&settings_path);
        let games = Rc::new(VecModel::default());
        ui.set_games(ModelRc::from(games.clone()));
        ui.set_covers_enabled(settings.covers_enabled == Some(true));
        ui.set_sound_enabled(!settings.muted);
        ui.window().set_fullscreen(settings.fullscreen);
        ui.set_backdrop_pattern(backdrop_pattern());
        ui.set_pad_icons(PadIcons {
            dpad: icons::dpad(),
            a: icons::button_a(),
            x: icons::button_x(),
            view: icons::button_view(),
            options: icons::button_options(),
        });
        ui.set_launch_timeline(LaunchTimeline {
            cartridge_inserted: launch_timeline::CARTRIDGE_INSERTED.as_millis() as i64,
            screen_on: launch_timeline::SCREEN_ON.as_millis() as i64,
            zoom_start: launch_timeline::ZOOM_START.as_millis() as i64,
            zoom_end: launch_timeline::ZOOM_END.as_millis() as i64,
            launch_end: launch_timeline::LAUNCH_END.as_millis() as i64,
        });

        Self {
            ui: ui.as_weak(),
            games,
            roms: RefCell::new(Vec::new()),
            sounds: Sounds::spawn(settings.muted),
            music_active: Cell::new(false),
            pending_launch: RefCell::new(None),
            settings: RefCell::new(settings),
            settings_path,
            covers,
            events,
        }
    }

    fn interactive_ui(&self) -> Option<LauncherWindow> {
        self.ui
            .upgrade()
            .filter(|ui| !ui.get_busy() && !ui.get_launching())
    }

    fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.borrow_mut();
        change(&mut settings);
        if let Err(e) = settings.save(&self.settings_path) {
            eprintln!("Warning: could not save the settings: {e}");
        }
    }

    async fn show_error(&self, title: &str, description: String) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        ui.set_busy(true);
        self.sounds.play(Effect::Error);

        AsyncMessageDialog::new()
            .set_title(title)
            .set_description(description)
            .set_parent(&ui.window().window_handle())
            .show()
            .await;
        ui.set_busy(false);
    }

    async fn ask_to_download_covers(&self) {
        if self.settings.borrow().covers_enabled.is_some() || self.roms.borrow().is_empty() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        ui.set_busy(true);

        let answer = AsyncMessageDialog::new()
            .set_title("Download game covers?")
            .set_description(
                "Covers and screenshots come from the libretro-thumbnails project on GitHub and \
                 are saved only on this computer. The name of each game you browse is sent to GitHub.\n\n\
                 You can change this at any time by pressing C.",
            )
            .set_buttons(MessageButtons::YesNo)
            .set_parent(&ui.window().window_handle())
            .show()
            .await;

        ui.set_busy(false);
        self.set_covers_enabled(&ui, answer == MessageDialogResult::Yes);
    }

    fn set_covers_enabled(&self, ui: &LauncherWindow, enabled: bool) {
        ui.set_covers_enabled(enabled);
        self.update_settings(|settings| settings.covers_enabled = Some(enabled));
    }

    fn toggle_covers(&self) {
        let Some(ui) = self.interactive_ui() else {
            return;
        };
        let enabled = !ui.get_covers_enabled();
        self.play_switch(enabled);
        self.set_covers_enabled(&ui, enabled);
        self.request_covers();
    }

    fn toggle_sound(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let enabled = !ui.get_sound_enabled();
        ui.set_sound_enabled(enabled);
        self.sounds.set_muted(!enabled);
        self.play_switch(enabled);
        self.update_settings(|settings| settings.muted = !enabled);
    }

    fn play_switch(&self, enabled: bool) {
        self.sounds.play(if enabled {
            Effect::SwitchOn
        } else {
            Effect::SwitchOff
        });
    }

    fn toggle_fullscreen(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let fullscreen = !ui.window().is_fullscreen();
        ui.window().set_fullscreen(fullscreen);
        self.update_settings(|settings| settings.fullscreen = fullscreen);
    }

    fn begin_intro(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_begin_intro();
        }
    }

    fn update_music(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let active = ui.get_focused() && !ui.get_launching();
        if self.music_active.replace(active) != active {
            self.sounds.set_music_active(active);
        }
    }

    fn select_folder(self: &Rc<Self>) {
        let Some(ui) = self.interactive_ui() else {
            return;  // there is already a file dialog open
        };
        // flag busy to avoid disable clicking buttons while file dialog is open
        ui.set_busy(true);
        self.sounds.play(Effect::SelectFolder);

        let dialog = AsyncFileDialog::new().set_parent(&ui.window().window_handle());
        let launcher = Rc::clone(self);
        slint::spawn_local(async move {
            let folder = dialog.pick_folder().await;
            ui.set_busy(false);
            if let Some(folder) = folder {
                launcher.remember_selected_rom();
                launcher.load_folder(folder.path().to_path_buf(), true);
            }
        })
        .ok();
    }

    fn load_folder(&self, folder: PathBuf, picked_by_user: bool) {
        let Some(ui) = self.interactive_ui() else {
            return;
        };
        ui.set_busy(true);
        ui.set_placeholder(LOADING_TEXT.into());

        let events = self.events.clone();
        thread::spawn(move || {
            let result = scan_folder(&folder);
            events
                .send(LauncherEvent::FolderScanned {
                    folder,
                    result,
                    picked_by_user,
                })
                .ok();
        });
    }

    fn restore_last_folder(&self) {
        let last_folder = self.settings.borrow().last_folder.clone();
        if let Some(folder) = last_folder {
            self.load_folder(folder, false);
        }
    }

    fn handle_event(self: &Rc<Self>, event: LauncherEvent) {
        match event {
            LauncherEvent::FolderScanned {
                folder,
                result,
                picked_by_user,
            } => self.finish_loading(folder, result, picked_by_user),
            LauncherEvent::CoverUpdated { crc, update } => match update {
                CoverUpdate::Cover(result) => self.apply_cover(crc, result),
                CoverUpdate::Backdrop(backdrop) => self.apply_backdrop(crc, backdrop),
            },
        }
    }

    fn finish_loading(
        self: &Rc<Self>,
        folder: PathBuf,
        result: std::io::Result<ScannedFolder>,
        picked_by_user: bool,
    ) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        ui.set_busy(false);
        ui.set_placeholder(SELECT_FOLDER_TEXT.into());

        let scanned = match result {
            Ok(scanned) => scanned,
            Err(e) => {
                eprintln!("Warning: could not read {}: {e}", folder.display());
                if picked_by_user {
                    let launcher = Rc::clone(self);
                    slint::spawn_local(async move {
                        launcher
                            .show_error("Error reading folder", e.to_string())
                            .await;
                    })
                    .ok();
                }
                return;
            }
        };

        for error in &scanned.errors {
            eprintln!("Warning: skipped ROM {error}");
        }
        self.show_roms(&ui, scanned.roms);
        self.update_settings(|settings| settings.last_folder = Some(folder));

        let launcher = Rc::clone(self);
        let errors = scanned.errors;
        slint::spawn_local(async move {
            if picked_by_user && !errors.is_empty() {
                launcher
                    .show_error("Some roms failed to load", errors.join("\n"))
                    .await;
            }
            launcher.ask_to_download_covers().await;
            launcher.request_covers();
        })
        .ok();
    }

    fn show_roms(&self, ui: &LauncherWindow, scanned: Vec<ScannedRom>) {
        let last_rom = self.settings.borrow().last_rom.clone();
        let selected = scanned
            .iter()
            .position(|rom| last_rom.is_some() && rom.path.file_name() == last_rom.as_deref().map(Path::as_os_str))
            .unwrap_or(0);

        if scanned.is_empty() {
            ui.set_placeholder(NO_ROMS_TEXT.into());
        }
        ui.set_selected_index(-1);
        self.games.set_vec(
            scanned
                .iter()
                .map(|rom| GameEntry {
                    title: rom.title.as_str().into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        );
        let has_roms = !scanned.is_empty();
        *self.roms.borrow_mut() = scanned
            .into_iter()
            .map(|rom| RomFile {
                path: rom.path,
                crc: rom.crc,
                cover_settled: false,
            })
            .collect();
        ui.set_selected_index(if has_roms { selected as i32 } else { -1 });
    }

    fn apply_cover(&self, crc: u32, result: CoverResult) {
        let artwork = result.artwork.map(|artwork| {
            let [r, g, b] = artwork.accent;
            GameEntry {
                title: Default::default(),
                cover: Image::from_rgba8(artwork.cover),
                screen: Image::from_rgba8(artwork.screen),
                accent: Color::from_rgb_u8(r, g, b),
                has_cover: true,
                ..Default::default()
            }
        });

        for (index, rom) in self.roms.borrow_mut().iter_mut().enumerate() {
            if rom.crc != crc {
                continue;
            }
            rom.cover_settled = result.settled;

            let Some(mut game) = self.games.row_data(index) else {
                continue;
            };
            if let Some(artwork) = &artwork {
                game = GameEntry {
                    title: game.title,
                    ..artwork.clone()
                };
            }
            if let Some(title) = &result.title {
                game.title = title.into();
            }
            self.games.set_row_data(index, game);
        }
    }

    fn apply_backdrop(&self, crc: u32, backdrop: SharedPixelBuffer<Rgba8Pixel>) {
        let backdrop = Image::from_rgba8(backdrop);
        for (index, rom) in self.roms.borrow().iter().enumerate() {
            if rom.crc != crc {
                continue;
            }
            if let Some(mut game) = self.games.row_data(index) {
                game.backdrop = backdrop.clone();
                game.has_backdrop = true;
                self.games.set_row_data(index, game);
            }
        }
    }

    fn selected_rom_index(&self) -> Option<usize> {
        let index = usize::try_from(self.ui.upgrade()?.get_selected_index()).ok()?;
        (index < self.roms.borrow().len()).then_some(index)
    }

    fn request_covers(&self) {
        if self.settings.borrow().covers_enabled != Some(true) {
            return;
        }
        let Some(selected) = self.selected_rom_index() else {
            return;
        };
        let crcs = covers_to_request(&self.roms.borrow(), selected);
        if !crcs.is_empty() {
            self.covers.request(crcs);
        }
    }

    fn remember_selected_rom(&self) {
        let Some(selected) = self.selected_rom_index() else {
            return;
        };
        let file_name = self.roms.borrow()[selected].path.file_name().map(PathBuf::from);
        self.update_settings(|settings| settings.last_rom = file_name);
    }

    fn handle_gamepad(self: &Rc<Self>, update: GamepadUpdate) {
        let Some(ui) = self.ui.upgrade().filter(LauncherWindow::get_focused) else {
            return;
        };
        if update.touched {
            ui.set_gamepad_active(true);
        }
        for action in update.actions {
            if !ui.get_busy() {
                self.perform(&ui, action);
            }
        }
    }

    fn perform(self: &Rc<Self>, ui: &LauncherWindow, action: LauncherAction) {
        match action {
            LauncherAction::PreviousRom => ui.invoke_prev_rom(),
            LauncherAction::NextRom => ui.invoke_next_rom(),
            LauncherAction::Start => {
                ui.invoke_flash(Control::A);
                self.start_emulator();
            }
            LauncherAction::SelectFolder => {
                ui.invoke_flash(Control::Select);
                self.select_folder();
            }
            LauncherAction::ToggleCovers => self.toggle_covers(),
            LauncherAction::ToggleSound => self.toggle_sound(),
        }
    }

    fn start_emulator(self: &Rc<Self>) {
        if self.pending_launch.borrow().is_some() {
            self.finish_launch();
            return;
        }
        let Some(ui) = self.interactive_ui() else {
            return;
        };
        let Some(selected) = self.selected_rom_index() else {
            return;
        };
        let path = self.roms.borrow()[selected].path.clone();
        self.remember_selected_rom();
        *self.pending_launch.borrow_mut() = Some(path);
        self.sounds.play(Effect::Launch);
        ui.invoke_begin_launch();

        let launcher = Rc::clone(self);
        Timer::single_shot(launch_timeline::LAUNCH_END, move || launcher.finish_launch());
    }

    fn finish_launch(self: &Rc<Self>) {
        let Some(rom_path) = self.pending_launch.borrow_mut().take() else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else {
            return;
        };

        let fullscreen = ui.window().is_fullscreen();
        let spawned = std::env::current_exe()
            .map_err(|e| format!("Executable not found: {e}"))
            .and_then(|exe| {
                let mut command = Command::new(exe);
                command.arg("--emulator").arg(rom_path);
                if fullscreen {
                    command.arg("--fullscreen");
                }
                command.spawn().map_err(|e| e.to_string())
            });

        match spawned {
            Ok(_) => {
                self.sounds.stop();
                ui.hide().ok();
            }
            Err(e) => {
                ui.invoke_cancel_launch();
                let launcher = Rc::clone(self);
                slint::spawn_local(async move {
                    launcher.show_error("Error starting emulator", e).await;
                })
                .ok();
            }
        }
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    let ui = LauncherWindow::new()?;
    let (events, received_events) = mpsc::channel();
    let launcher = Rc::new(Launcher::new(&ui, events));

    let on_select_folder = Rc::clone(&launcher);
    ui.on_select_folder_clicked(move || on_select_folder.select_folder());

    let on_start_emulator = Rc::clone(&launcher);
    ui.on_start_emulator_clicked(move || on_start_emulator.start_emulator());

    let on_toggle_covers = Rc::clone(&launcher);
    ui.on_toggle_covers_clicked(move || on_toggle_covers.toggle_covers());

    let on_toggle_sound = Rc::clone(&launcher);
    ui.on_toggle_sound_clicked(move || on_toggle_sound.toggle_sound());

    let on_toggle_fullscreen = Rc::clone(&launcher);
    ui.on_toggle_fullscreen_clicked(move || on_toggle_fullscreen.toggle_fullscreen());

    let on_moved = Rc::clone(&launcher);
    ui.on_moved(move |direction| {
        on_moved.sounds.play(if direction > 0 {
            Effect::NextRom
        } else {
            Effect::PreviousRom
        });
    });

    let on_selection_changed = Rc::clone(&launcher);
    ui.on_selection_changed(move || on_selection_changed.request_covers());

    let on_close = Rc::clone(&launcher);
    ui.window().on_close_requested(move || {
        on_close.sounds.stop();
        on_close.pending_launch.borrow_mut().take();
        on_close.remember_selected_rom();
        CloseRequestResponse::HideWindow
    });

    launcher.restore_last_folder();

    let mut gamepad = GamepadInput::new();
    let mut intro_pending = true;
    let tick_launcher = Rc::clone(&launcher);
    let tick_timer = Timer::default();
    tick_timer.start(TimerMode::Repeated, TICK_INTERVAL, move || {
        if std::mem::take(&mut intro_pending) {
            tick_launcher.begin_intro();
        }
        for event in received_events.try_iter() {
            tick_launcher.handle_event(event);
        }
        tick_launcher.handle_gamepad(gamepad.poll());
        tick_launcher.update_music();
    });

    ui.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom(crc: u32, cover_settled: bool) -> RomFile {
        RomFile {
            path: PathBuf::from(format!("{crc}.gb")),
            crc,
            cover_settled,
        }
    }

    #[test]
    fn gamepad_buttons_have_launcher_actions() {
        for (button, action) in [
            (Button::DPadLeft, Some(LauncherAction::PreviousRom)),
            (Button::DPadRight, Some(LauncherAction::NextRom)),
            (Button::South, Some(LauncherAction::Start)),
            (Button::North, Some(LauncherAction::Start)),
            (Button::Select, Some(LauncherAction::SelectFolder)),
            (Button::West, Some(LauncherAction::ToggleCovers)),
            (Button::Start, Some(LauncherAction::ToggleSound)),
            (Button::East, None),
            (Button::DPadUp, None),
        ] {
            assert_eq!(action_for_button(button), action, "{button:?}");
        }
    }

    #[test]
    fn stick_moves_once_per_tilt() {
        let mut stick = StickTracker::default();

        assert_eq!(stick.update(0.2), None);
        assert_eq!(stick.update(0.8), Some(LauncherAction::NextRom));
        assert_eq!(stick.update(1.0), None);
        assert_eq!(stick.update(0.0), None);
        assert_eq!(stick.update(0.9), Some(LauncherAction::NextRom));
        assert_eq!(stick.update(-0.9), Some(LauncherAction::PreviousRom));
    }

    #[test]
    fn selected_cover_comes_before_its_neighbors() {
        let roms = [rom(1, false), rom(2, false), rom(3, false), rom(4, false)];
        assert_eq!(covers_to_request(&roms, 0), [1, 2, 4]);
        assert_eq!(covers_to_request(&roms, 3), [4, 1, 3]);
    }

    #[test]
    fn settled_and_repeated_covers_are_not_requested() {
        assert_eq!(covers_to_request(&[rom(1, false)], 0), [1]);
        assert_eq!(
            covers_to_request(&[rom(1, true), rom(2, false), rom(2, false)], 0),
            [2]
        );
        assert!(covers_to_request(&[], 0).is_empty());
    }
}
