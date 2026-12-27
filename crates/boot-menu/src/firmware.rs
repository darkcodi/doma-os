//! Talks to the firmware: its files, its display, its keyboard, and the variables that systemd-boot listens to.
//!
//! What it says to systemd-boot is gone when the computer is switched off, so a wish can never outlive the start it is for.
//! <https://systemd.io/BOOT_LOADER_INTERFACE/>

use alloc::string::String;
use alloc::vec::Vec;
use core::time::Duration;
use doma_boot_menu::canvas::Kit;
use doma_boot_menu::colors::DESK;
use doma_boot_menu::entries::{self, Entry, Wishes};
use doma_boot_menu::menu::{Action, Key, Menu};
use doma_boot_menu::names::Notes;
use doma_boot_menu::scale;
use doma_boot_menu::screens::{self, Drawn};
use doma_boot_menu::trust::{SIZE, State};
use uefi::boot::{
    self, EventType, LoadImageSource, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol,
    TimerTrigger, Tpl,
};
use uefi::proto::ProtocolPointer;
use uefi::proto::console::gop::{
    BltOp, BltPixel, BltRegion, EdidActive, EdidDiscovered, GraphicsOutput,
};
use uefi::proto::console::text::{self, ScanCode};
use uefi::proto::device_path::DevicePath;
use uefi::proto::device_path::build::{DevicePathBuilder, media::FilePath};
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::media::file::{Directory, File, FileAttribute, FileMode, RegularFile};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::runtime::{self, ResetType, VariableAttributes, VariableVendor};
use uefi::{CStr16, CString16, Event, Handle, Status, cstr16, guid, system};

const LOADER: VariableVendor = VariableVendor(guid!("4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"));
const TIMEOUT: &CStr16 = cstr16!("LoaderConfigTimeout");
const ONCE: &CStr16 = cstr16!("LoaderEntryOneShot");

/// If this program or the firmware gets stuck, the computer restarts after so many seconds.
const WATCHDOG: usize = 30;
/// What a firmware gives everything that it starts.
const WATCHDOG_BEFORE: usize = 5 * 60;

/// How systemd-boot is started.
enum Way {
    /// As if this program weren't there.
    Plain,
    /// With its menu, which waits for somebody.
    Others,
    /// Without its menu. It takes what it would have taken anyway.
    GoOn,
    /// Without its menu, and with this version.
    Start(CString16),
}

#[uefi::entry]
fn main() -> Status {
    _ = boot::set_watchdog_timer(WATCHDOG, 0x10000, None);
    let way = menu().unwrap_or(Way::Plain);
    _ = boot::set_watchdog_timer(WATCHDOG_BEFORE, 0, None);
    hand_over(way)
}

/// Ends this program with an error. Then the firmware starts the next one on its list, which is systemd-boot.
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    _ = unsafe {
        boot::exit(
            boot::image_handle(),
            Status::ABORTED,
            0,
            core::ptr::null_mut(),
        )
    };
    loop {
        core::hint::spin_loop();
    }
}

fn hand_over(way: Way) -> Status {
    let set = |name, text: &CStr16| {
        // Never for the next start, and not for the system either.
        let attributes = VariableAttributes::BOOTSERVICE_ACCESS;
        _ = runtime::set_variable(name, &LOADER, attributes, text.as_bytes());
    };
    let forget = || {
        set(TIMEOUT, cstr16!("menu-force"));
        if variable(ONCE).is_some() {
            _ = runtime::delete_variable(ONCE, &LOADER);
        }
    };
    match &way {
        Way::Plain => {}
        Way::Others => forget(),
        Way::GoOn => set(TIMEOUT, cstr16!("menu-disabled")),
        Way::Start(id) => {
            set(TIMEOUT, cstr16!("menu-disabled"));
            if variable(ONCE).is_some() {
                _ = runtime::delete_variable(ONCE, &LOADER);
            }
            set(ONCE, id);
        }
    }
    let status = start_systemd_boot();
    if status == Status::SUCCESS || matches!(way, Way::Plain | Way::Others) {
        return status;
    }
    // It couldn't start that version. Its own menu has the others, and says what is wrong.
    forget();
    start_systemd_boot()
}

fn start_systemd_boot() -> Status {
    let start = |path: &CStr16| -> uefi::Result<Handle> {
        let own = open::<LoadedImage>(boot::image_handle())?;
        let device = own.device().ok_or(Status::NOT_FOUND)?;
        let device = open::<DevicePath>(device)?;
        let mut bytes = Vec::new();
        let mut whole = DevicePathBuilder::with_vec(&mut bytes);
        for node in device.node_iter() {
            whole = whole.push(&node).map_err(|_| Status::BAD_BUFFER_SIZE)?;
        }
        let whole = whole
            .push(&FilePath { path_name: path })
            .map_err(|_| Status::BAD_BUFFER_SIZE)?;
        let source = LoadImageSource::FromDevicePath {
            device_path: whole.finalize().map_err(|_| Status::BAD_BUFFER_SIZE)?,
            boot_policy: Default::default(),
        };
        boot::load_image(boot::image_handle(), source)
    };
    // The second one is its copy at the place where every firmware looks.
    let image = start(cstr16!("\\EFI\\systemd\\systemd-bootx64.efi"))
        .or_else(|_| start(cstr16!("\\EFI\\BOOT\\BOOTX64.EFI")));
    match image.and_then(boot::start_image) {
        Ok(()) => Status::SUCCESS,
        Err(error) => error.status(),
    }
}

/// Nothing if something is missing that the menu needs.
fn menu() -> Option<Way> {
    let began = ticks();
    let own = open::<LoadedImage>(boot::image_handle()).ok()?;
    let mut disk = open::<SimpleFileSystem>(own.device()?)
        .ok()?
        .open_volume()
        .ok()?;

    let mut file = StateFile::open(&mut disk)?;
    let mut state = file.read();
    if state.stays_away() {
        return None;
    }
    state.stuck += 1;
    // Without this note, a computer that hangs would hang again the next time.
    file.write(&state)?;
    #[cfg(feature = "trouble")]
    trouble(&mut disk);

    let notes =
        Notes::read(&text(&mut disk, cstr16!("\\EFI\\doma\\menu.conf")).unwrap_or_default());
    let mut display = Display::open()?;
    let size = display.size();
    let kit = Kit::new(scale::scale(
        notes.scale,
        display.edid().as_deref(),
        (size.0 as u32, size.1 as u32),
    ));
    display.clear();
    display.show(&screens::quiet(&kit, size, &notes, true));

    let entries = read_entries(&mut disk);
    if entries.is_empty() {
        return None;
    }
    let wishes = Wishes {
        once: variable(ONCE),
        preferred: variable(cstr16!("LoaderEntryPreferred")),
        default: variable(cstr16!("LoaderEntryDefault")),
    };
    let conf = text(&mut disk, cstr16!("\\loader\\loader.conf")).unwrap_or_default();
    let default = entries::default(&entries, &wishes, &conf);
    let mut menu = Menu::new(&entries, default, state.last.as_deref(), &notes);
    menu.has_firmware = has_firmware_settings();
    menu.has_buttons = notes.look != doma_boot_menu::names::Look::Whole;
    menu.room_for(screens::rows(notes.look, &kit, size));
    // `systemctl reboot --boot-loader-menu=20` asks for the menu.
    let asked = variable(cstr16!("LoaderConfigTimeoutOneShot"));
    if asked.is_some() {
        _ = runtime::delete_variable(cstr16!("LoaderConfigTimeoutOneShot"), &LOADER);
        menu.seconds = asked
            .as_ref()
            .and_then(|seconds| seconds.parse().ok())
            .filter(|seconds| *seconds > 0);
    }

    let mut keys = Keys::new()?;
    let ready = ticks();
    let mut took = None;
    let opens = menu.opens_by_itself() || asked.is_some() || {
        let key = keys.wait(Some(Duration::from_millis(notes.wait.into())));
        // The clock of the processor has no unit, but how long this was is known.
        if key.is_none() && notes.wait > 0 {
            let waited = (ticks() - ready).max(1);
            took = Some((ready - began).saturating_mul(notes.wait.into()) / waited);
        }
        // Whoever presses Return doesn't want to wait.
        key.is_some_and(|key| key != Key::Return)
    };
    let action = if opens {
        // Somebody may think for as long as they like.
        _ = boot::set_watchdog_timer(0, 0, None);
        let action = choose(&mut menu, &notes, &kit, &mut display, &mut keys, || {
            state.stuck = 0;
            _ = file.write(&state);
        });
        _ = boot::set_watchdog_timer(WATCHDOG, 0x10000, None);
        action
    } else {
        Action::GoOn
    };

    let started = match action {
        Action::Start(number) => Some(number),
        Action::GoOn => Some(menu.default),
        _ => None,
    };
    let id = started.and_then(|number| Some(menu.versions.get(number)?.id.clone()));
    if id.is_some() {
        state.last.clone_from(&id);
        display.clear_unless_quiet(opens);
        display.show(&screens::quiet(&kit, size, &notes, false));
    }
    state.stuck = 0;
    state.took = took;
    file.write(&state)?;
    Some(match action {
        Action::Start(_) => Way::Start(CString16::try_from(id?.as_str()).ok()?),
        Action::GoOn => Way::GoOn,
        Action::Firmware => {
            show_firmware_settings();
            // It didn't.
            Way::Others
        }
        Action::Others | Action::Draw => Way::Others,
    })
}

/// The menu itself, until somebody has decided or the time is over. `somebody` is called once, after the first key: whoever
/// can use the menu can also switch the computer off in it, and that doesn't mean that it was stuck.
fn choose(
    menu: &mut Menu,
    notes: &Notes,
    kit: &Kit,
    display: &mut Display,
    keys: &mut Keys,
    somebody: impl FnOnce(),
) -> Action {
    let mut somebody = Some(somebody);
    loop {
        display.show(&screens::menu(notes.look, kit, display.size(), menu));
        let action = match keys.wait(menu.seconds.map(|_| Duration::from_secs(1))) {
            Some(key) => {
                if let Some(somebody) = somebody.take() {
                    somebody();
                }
                menu.press(key)
            }
            None => menu.tick().unwrap_or(Action::Draw),
        };
        if action != Action::Draw {
            return action;
        }
    }
}

/// For the tests: the ways in which this can go wrong.
#[cfg(feature = "trouble")]
fn trouble(disk: &mut Directory) {
    match text(disk, cstr16!("\\EFI\\doma\\trouble"))
        .as_deref()
        .map(str::trim)
    {
        Some("hang") => loop {
            core::hint::spin_loop();
        },
        Some("panic") => panic!("as a test wants it"),
        _ => {}
    }
}

fn ticks() -> u64 {
    // Every processor for this program has one.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Without taking it away from anybody. The firmware also draws its text on the display that this program draws on, and
/// systemd-boot needs that later.
fn open<P: ProtocolPointer + ?Sized>(handle: Handle) -> uefi::Result<ScopedProtocol<P>> {
    let parameters = OpenProtocolParams {
        handle,
        agent: boot::image_handle(),
        controller: None,
    };
    unsafe { boot::open_protocol::<P>(parameters, OpenProtocolAttributes::GetProtocol) }
}

fn variable(name: &CStr16) -> Option<String> {
    let (bytes, _) = runtime::get_variable_boxed(name, &LOADER).ok()?;
    let letters = bytes
        .as_chunks()
        .0
        .iter()
        .map(|letter| u16::from_le_bytes(*letter));
    let text: Result<String, _> =
        char::decode_utf16(letters.take_while(|letter| *letter != 0)).collect();
    text.ok().filter(|text| !text.is_empty())
}

// --- Files

fn file(disk: &mut Directory, path: &CStr16, mode: FileMode) -> Option<RegularFile> {
    let file = disk.open(path, mode, FileAttribute::empty()).ok()?;
    file.into_regular_file()
}

/// Small ones only: nothing that is read here is long.
fn text(disk: &mut Directory, path: &CStr16) -> Option<String> {
    let mut file = file(disk, path, FileMode::Read)?;
    let mut bytes = alloc::vec![0; 64 * 1024];
    let mut length = 0;
    while length < bytes.len() {
        match file.read(&mut bytes[length..]).ok()? {
            0 => break,
            more => length += more,
        }
    }
    bytes.truncate(length);
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn read_entries(disk: &mut Directory) -> Vec<Entry> {
    let folder = disk.open(
        cstr16!("\\loader\\entries"),
        FileMode::Read,
        FileAttribute::empty(),
    );
    let Some(mut folder) = folder.ok().and_then(|folder| folder.into_directory()) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    while let Ok(Some(found)) = folder.read_entry_boxed() {
        let name = found.file_name();
        if !found.is_directory()
            && let Some(content) = text(&mut folder, name)
        {
            entries.extend(Entry::read(&String::from(name), &content));
        }
    }
    // systemd-boot leaves those out whose kernel is gone.
    entries.retain(|entry| {
        let Some(path) = &entry.loader else {
            return true;
        };
        CString16::try_from(path.as_str())
            .is_ok_and(|path| file(disk, &path, FileMode::Read).is_some())
    });
    entries::sort(&mut entries);
    entries
}

struct StateFile(RegularFile);

impl StateFile {
    fn open(disk: &mut Directory) -> Option<StateFile> {
        let path = cstr16!("\\EFI\\doma\\state");
        file(disk, path, FileMode::ReadWrite)
            .or_else(|| file(disk, path, FileMode::CreateReadWrite))
            .map(StateFile)
    }

    fn read(&mut self) -> State {
        let mut bytes = [0; SIZE];
        let length = self.0.read(&mut bytes).unwrap_or(0);
        State::read(&bytes[..length])
    }

    fn write(&mut self, state: &State) -> Option<()> {
        self.0.set_position(0).ok()?;
        self.0.write(&state.write()).ok()?;
        self.0.flush().ok()
    }
}

// --- The display

struct Display(ScopedProtocol<GraphicsOutput>);

impl Display {
    fn open() -> Option<Display> {
        // The cursor of the text would blink in the picture.
        system::with_stdout(|out| _ = out.enable_cursor(false));
        let first = || open(boot::get_handle_for_protocol::<GraphicsOutput>().ok()?).ok();
        let mut display = Display(
            console()
                .and_then(|handle| open(handle).ok())
                .or_else(first)?,
        );
        // The kernel takes over the display as it is. So it should be what the panel really has.
        if let Some((width, height)) = display.edid().and_then(|edid| own_size(&edid))
            && display.0.current_mode_info().resolution() != (width, height)
            && let Some(mode) = display
                .0
                .modes()
                .find(|mode| mode.info().resolution() == (width, height))
        {
            _ = display.0.set_mode(&mode);
        }
        Some(display)
    }

    fn size(&self) -> (i32, i32) {
        let (width, height) = self.0.current_mode_info().resolution();
        (width as i32, height as i32)
    }

    /// What the display says about itself. With several of them, the first one counts.
    fn edid(&self) -> Option<Vec<u8>> {
        let long = |edid: Option<&[u8]>| edid.filter(|edid| edid.len() >= 128).map(<[u8]>::to_vec);
        let active = boot::find_handles::<EdidActive>().unwrap_or_default();
        let discovered = boot::find_handles::<EdidDiscovered>().unwrap_or_default();
        active
            .into_iter()
            .find_map(|handle| long(open::<EdidActive>(handle).ok()?.edid()))
            .or_else(|| {
                let mut handles = discovered.into_iter();
                handles.find_map(|handle| long(open::<EdidDiscovered>(handle).ok()?.edid()))
            })
    }

    fn clear(&mut self) {
        let [_, red, green, blue] = DESK.to_be_bytes();
        let (width, height) = self.0.current_mode_info().resolution();
        _ = self.0.blt(BltOp::VideoFill {
            color: BltPixel::new(red, green, blue),
            dest: (0, 0),
            dims: (width, height),
        });
    }

    /// The menu may have been larger than the dialog that comes after it.
    fn clear_unless_quiet(&mut self, menu: bool) {
        if menu {
            self.clear();
        }
    }

    fn show(&mut self, drawn: &Drawn) {
        let canvas = &drawn.canvas;
        // Both are blue, green, red and a byte that nobody reads.
        let pixels = canvas.pixels.as_ptr().cast::<BltPixel>();
        let buffer = unsafe { core::slice::from_raw_parts(pixels, canvas.pixels.len()) };
        // What doesn't fit is left out. That can only be on a display that is smaller than any.
        let (whole, _) = (self.size(), ());
        let (left, top) = (drawn.left.max(0), drawn.top.max(0));
        let (from_x, from_y) = (left - drawn.left, top - drawn.top);
        let width = (canvas.width - from_x).min(whole.0 - left);
        let height = (canvas.height - from_y).min(whole.1 - top);
        if width <= 0 || height <= 0 {
            return;
        }
        _ = self.0.blt(BltOp::BufferToVideo {
            buffer,
            src: BltRegion::SubRectangle {
                coords: (from_x as usize, from_y as usize),
                px_stride: canvas.width as usize,
            },
            dest: (left as usize, top as usize),
            dims: (width as usize, height as usize),
        });
    }
}

/// Where the firmware writes its text. If there are several displays, that is all of them at once.
fn console() -> Option<Handle> {
    let table = uefi::table::system_table_raw()?;
    unsafe { Handle::from_ptr(table.as_ref().stdout_handle) }
}

/// The first and best picture that a display names.
fn own_size(edid: &[u8]) -> Option<(usize, usize)> {
    let at = |place: usize| usize::from(edid[place]);
    let width = at(56) + (at(58) >> 4 << 8);
    let height = at(59) + (at(61) >> 4 << 8);
    (width > 0 && height > 0).then_some((width, height))
}

// --- The keyboard

struct Keys {
    /// A key, and the end of the time.
    events: [Event; 2],
}

impl Keys {
    fn new() -> Option<Keys> {
        let key = system::with_stdin(|keyboard| keyboard.wait_for_key_event().ok())?;
        let time = unsafe { boot::create_event(EventType::TIMER, Tpl::APPLICATION, None, None) };
        Some(Keys {
            events: [key, time.ok()?],
        })
    }

    /// Nothing comes back once the time is over.
    fn wait(&mut self, time: Option<Duration>) -> Option<Key> {
        let end = time.map_or(TimerTrigger::Cancel, TimerTrigger::Relative);
        _ = boot::set_timer(&self.events[1], end);
        loop {
            // Also without waiting: whoever was quick has pressed it already.
            if let Some(key) = system::with_stdin(|keyboard| keyboard.read_key().ok().flatten()) {
                return Some(named(key));
            }
            let events = if time.is_some() {
                &self.events[..]
            } else {
                &self.events[..1]
            };
            match boot::wait_for_event(events) {
                Ok(1) => return None,
                Ok(_) => {}
                // A keyboard that can't be waited for. The computer starts as if nobody were there.
                Err(_) => return Some(Key::Escape),
            }
        }
    }
}

fn named(key: text::Key) -> Key {
    match key {
        text::Key::Special(ScanCode::UP) => Key::Up,
        text::Key::Special(ScanCode::DOWN) => Key::Down,
        text::Key::Special(ScanCode::PAGE_UP) => Key::PageUp,
        text::Key::Special(ScanCode::PAGE_DOWN) => Key::PageDown,
        text::Key::Special(ScanCode::HOME) => Key::Home,
        text::Key::Special(ScanCode::END) => Key::End,
        text::Key::Special(ScanCode::LEFT) => Key::Left,
        text::Key::Special(ScanCode::RIGHT) => Key::Right,
        text::Key::Special(ScanCode::ESCAPE) => Key::Escape,
        text::Key::Special(_) => Key::Other,
        text::Key::Printable(letter) => match char::from(letter) {
            '\r' | '\n' => Key::Return,
            '\t' => Key::Tab,
            letter => Key::Letter(letter),
        },
    }
}

// --- The settings of the firmware

const TO_SETTINGS: u64 = 1;

fn wishes_of_the_system(name: &CStr16) -> u64 {
    let read = runtime::get_variable_boxed(name, &VariableVendor::GLOBAL_VARIABLE).ok();
    read.and_then(|(bytes, _)| Some(u64::from_le_bytes(*bytes.first_chunk()?)))
        .unwrap_or(0)
}

fn has_firmware_settings() -> bool {
    wishes_of_the_system(cstr16!("OsIndicationsSupported")) & TO_SETTINGS != 0
}

/// Restarts, and doesn't come back if that worked.
fn show_firmware_settings() {
    let name = cstr16!("OsIndications");
    let wish = wishes_of_the_system(name) | TO_SETTINGS;
    let attributes = VariableAttributes::NON_VOLATILE
        | VariableAttributes::BOOTSERVICE_ACCESS
        | VariableAttributes::RUNTIME_ACCESS;
    let set = runtime::set_variable(
        name,
        &VariableVendor::GLOBAL_VARIABLE,
        attributes,
        &wish.to_le_bytes(),
    );
    if set.is_ok() {
        runtime::reset(ResetType::COLD, Status::SUCCESS, None);
    }
}
