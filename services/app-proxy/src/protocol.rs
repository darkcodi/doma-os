//! Which parts of Wayland the proxy passes on, and what each message means for a window that has to be rebuilt.
//!
//! An app sees only what is listed here. A message the proxy can't read can't be passed on, let alone be repeated on
//! the next compositor. The descriptions come from the same files that apps and compositors are generated from. What a
//! message *means* is written down here, by name, and [`Interfaces::new`] puts the two together once at the start.
//!
//! Left out on purpose:
//!
//! - Layers, screen locks and captures. They belong to Doma's own parts, which don't come through here.
//! - `wp_security_context_v1`. Sandboxed apps would connect to the compositor directly and close with it. Without it
//!   they use the app socket, like all others. The rooms of Doma have a proxy each, see [`crate::door`].
//! - `wp_linux_drm_syncobj_v1` (explicit sync). An app waits for points in time that a compositor which is gone never
//!   reaches. Without it, drivers sync by themselves.
//! - `wl_surface.get_release`, by offering `wl_compositor` up to version 6 only.

use std::sync::OnceLock;

use wayland_backend::protocol::{AllowNull, ArgumentType, Interface as Description, MessageDesc};
use wayland_client::{Proxy, protocol as core};
use wayland_protocols::{ext, wp, xdg};
use wayland_protocols_misc::{server_decoration, zwp_input_method_v2, zwp_virtual_keyboard_v1};
use wayland_protocols_wlr::data_control;

use crate::wire::{padded, word};

/// The private protocol between this proxy and Doma's compositor. See `protocol/doma-app-proxy-v1.xml`.
pub const OWN_PROTOCOL: &str = "doma_app_proxy_v1";

/// Opcodes the proxy sends by itself. A test compares them with the descriptions.
pub mod op {
    pub const DISPLAY_SYNC: u16 = 0;
    pub const DISPLAY_GET_REGISTRY: u16 = 1;
    pub const DISPLAY_ERROR: u16 = 0;
    pub const DISPLAY_DELETE_ID: u16 = 1;
    pub const REGISTRY_BIND: u16 = 0;
    pub const REGISTRY_GLOBAL: u16 = 0;
    pub const REGISTRY_GLOBAL_REMOVE: u16 = 1;
    pub const COMPOSITOR_CREATE_REGION: u16 = 1;
    pub const REGION_DESTROY: u16 = 0;
    pub const REGION_ADD: u16 = 1;
    pub const REGION_SUBTRACT: u16 = 2;
    pub const SHM_CREATE_POOL: u16 = 0;
    pub const POOL_CREATE_BUFFER: u16 = 0;
    pub const POOL_DESTROY: u16 = 1;
    pub const BUFFER_DESTROY: u16 = 0;
    pub const BUFFER_RELEASE: u16 = 0;
    pub const PIXEL_CREATE_BUFFER: u16 = 1;
    pub const DMABUF_CREATE_PARAMS: u16 = 1;
    pub const PARAMS_DESTROY: u16 = 0;
    pub const PARAMS_ADD: u16 = 1;
    pub const PARAMS_CREATE: u16 = 2;
    pub const PARAMS_CREATE_IMMED: u16 = 3;
    pub const PARAMS_FAILED: u16 = 1;
    pub const SURFACE_ATTACH: u16 = 1;
    pub const SURFACE_DAMAGE: u16 = 2;
    pub const SURFACE_FRAME: u16 = 3;
    pub const SURFACE_COMMIT: u16 = 6;
    pub const SURFACE_DAMAGE_BUFFER: u16 = 9;
    pub const SURFACE_LEAVE: u16 = 1;
    pub const SUBSURFACE_PLACE_ABOVE: u16 = 2;
    pub const SUBSURFACE_PLACE_BELOW: u16 = 3;
    pub const XDG_SURFACE_ACK_CONFIGURE: u16 = 4;
    pub const TOPLEVEL_SET_MAXIMIZED: u16 = 9;
    pub const TOPLEVEL_SET_FULLSCREEN: u16 = 11;
    pub const POPUP_DONE: u16 = 1;
    pub const POINTER_LEAVE: u16 = 1;
    pub const POINTER_FRAME: u16 = 5;
    pub const POINTER_AXIS_VALUE120: u16 = 9;
    pub const KEYBOARD_LEAVE: u16 = 2;
    pub const TOUCH_CANCEL: u16 = 4;
    pub const SEAT_GET_POINTER: u16 = 0;
    pub const SHAPE_GET_POINTER: u16 = 1;
    pub const DATA_DEVICE_SET_SELECTION: u16 = 1;
    pub const DATA_DEVICE_LEAVE: u16 = 2;
    pub const DATA_DEVICE_SELECTION: u16 = 5;
    pub const DATA_SOURCE_CANCELLED: u16 = 2;
    pub const PRIMARY_SET_SELECTION: u16 = 0;
    pub const PRIMARY_SELECTION: u16 = 1;
    pub const PRIMARY_SOURCE_CANCELLED: u16 = 1;
    pub const CONTROL_SET_SELECTION: u16 = 0;
    pub const CONTROL_SET_PRIMARY: u16 = 2;
    pub const CONTROL_SELECTION: u16 = 1;
    pub const CONTROL_PRIMARY_SELECTION: u16 = 3;
    pub const CONTROL_SOURCE_CANCELLED: u16 = 1;
    pub const TOKEN_DONE: u16 = 0;
    pub const TOKEN_COMMIT: u16 = 3;
    pub const ICON_MANAGER_CREATE_ICON: u16 = 1;
    pub const ICON_MANAGER_SET_ICON: u16 = 2;
    pub const ICON_DESTROY: u16 = 0;
    pub const ICON_SET_NAME: u16 = 1;
    pub const ICON_ADD_BUFFER: u16 = 2;
    pub const CALLBACK_DONE: u16 = 0;
    pub const FEEDBACK_DISCARDED: u16 = 2;
    pub const TEXT_INPUT_LEAVE: u16 = 1;
    pub const INPUT_METHOD_DEACTIVATE: u16 = 1;
    pub const INPUT_METHOD_DONE: u16 = 5;
    pub const LOCKED_UNLOCKED: u16 = 1;
    pub const IDLE_RESUMED: u16 = 1;
    pub const INHIBITOR_INACTIVE: u16 = 1;
    pub const IMPORTED_DESTROYED: u16 = 0;
    pub const TOOL_REMOVED: u16 = 5;
    pub const TOOL_PROXIMITY_OUT: u16 = 7;
    pub const TOOL_UP: u16 = 9;
    pub const TOOL_FRAME: u16 = 18;
    pub const TABLET_REMOVED: u16 = 4;
    pub const PAD_LEAVE: u16 = 6;
    pub const PAD_REMOVED: u16 = 7;

    /// Requests of the private protocol.
    pub const OWN_SET_PROCESS: u16 = 1;
    pub const OWN_SET_WINDOW: u16 = 2;
    pub const OWN_RESTORE_SELECTION: u16 = 3;
}

/// What the proxy does with a request besides passing it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Req {
    /// Nothing. It is about this moment, so the next compositor never hears of it.
    Pass,
    /// Makes an object that is made again with the same request.
    Create,
    /// Holds until the same slot is set again.
    Keep(u8),
    /// The same, from the next commit of the surface on.
    OnCommit(u8),
    /// All of them hold, such as the types a source offers.
    Collect,
    /// Holds for the window it names first, not for the object it is sent to.
    KeepForWindow(u8),
    Sync,
    GetRegistry,
    Bind,
    DestroyRegistry,
    AckGlobalRemove,
    CreateBuffer,
    ResizePool,
    AddPlane,
    CreateFromPlanes,
    AddRectangle,
    SubtractRectangle,
    Attach,
    /// Damage and offset: part of the next commit, and never repeated.
    Damage,
    DamageBuffer,
    Frame,
    Commit,
    PlaceAbove,
    PlaceBelow,
    AckConfigure,
    SetMaximized(bool),
    SetFullscreen(bool),
    GrabPopup,
    StartDrag,
    SetSelection,
    ControlSelection(u8),
    CommitText,
    CommitInputMethod,
    CommitToken,
    SetIcon,
    IconName,
    IconBuffer,
    Feedback,
}

/// What the proxy does with an event besides passing it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ev {
    Pass,
    Error,
    DeleteId,
    Global,
    GlobalRemove,
    /// Something a rebuilt object has told the app before, such as the picture formats.
    ToldOnce,
    ReleaseBuffer,
    PlanesDone,
    EnterOutput,
    LeaveOutput,
    PreferredScale,
    PreferredTransform,
    PreferredFraction,
    Capabilities,
    OutputName,
    PointerEnter,
    PointerLeave,
    /// Part of a pointer frame. Compositors older than version 5 send no frames.
    PointerPart,
    AxisDiscrete,
    KeyboardEnter,
    KeyboardLeave,
    TouchDown,
    TouchFinished,
    ConfigureWindow,
    ConfigureSurface,
    Cancelled,
    DragEnter,
    DragLeave,
    Selection,
    ControlSelection(u8),
    TokenDone,
    TextEnter,
    TextLeave,
    TextDone,
    TextAction,
    InputMethodOn,
    InputMethodOff,
    InputMethodDone,
    /// Turns something on that ends with the compositor: a locked pointer, an idle app, a grabbed shortcut.
    On,
    Off,
    GestureBegin,
    GestureEnd,
    ToolIn,
    ToolOut,
    ToolDown,
    ToolUp,
    PadEnter,
    PadLeave,
}

/// What an object is to the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Made again with the request that made it, then set up again.
    Plain,
    Display,
    Registry,
    Fixes,
    Callback,
    Feedback,
    Region,
    Pool,
    Buffer,
    Planes,
    Surface,
    Subsurface,
    XdgSurface,
    Toplevel,
    Popup,
    Seat,
    Output,
    Pointer,
    Keyboard,
    Touch,
    Gesture,
    /// A clipboard or primary selection of one seat.
    DataDevice,
    ControlDevice,
    Source,
    TextInput,
    InputMethod,
    Token,
    Icon,
    FractionalScale,
    CursorShape,
    /// Locked and confined pointers.
    Constraint,
    IdleNotification,
    Inhibitor,
    Tablet,
    TabletTool,
    TabletPad,
    /// Belongs to one compositor and ends with it: offers, imported and exported windows, parts of a tablet's pad.
    Passing,
}

/// One argument of a message, as far as the proxy has to understand it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    Word,
    /// A number that one compositor gave out and only that one understands.
    Serial,
    Text {
        optional: bool,
    },
    Bytes,
    Object {
        optional: bool,
        interface: Option<&'static str>,
    },
    New,
    Fd,
}

/// The most arguments of any message here. A test keeps it true.
const MOST_ARGUMENTS: usize = 12;

/// Where each argument of a message starts, counted from the end of the header.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spots([u16; MOST_ARGUMENTS]);

impl Spots {
    pub fn at(&self, argument: usize) -> usize {
        usize::from(self.0[argument])
    }
}

/// The bytes don't fit the description of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

#[derive(Debug)]
pub struct Message<M> {
    pub name: &'static str,
    pub since: u32,
    pub destroys: bool,
    pub args: Box<[Arg]>,
    /// What a new object is. `None` for `wl_registry.bind`, where the request itself says so.
    pub child: Option<&'static str>,
    pub means: M,
    pub has_fd: bool,
    /// Has no ids, serials or descriptors, so its bytes are the same on both sides.
    pub plain: bool,
}

impl<M> Message<M> {
    /// Checks the bytes after the header and finds the arguments in them.
    pub fn spots(&self, body: &[u8]) -> Result<Spots, Malformed> {
        let mut spots = Spots::default();
        let mut at = 0;
        for (argument, spot) in self.args.iter().zip(&mut spots.0) {
            *spot = at as u16;
            match argument {
                Arg::Fd => continue,
                Arg::Text { .. } | Arg::Bytes => {
                    if body.len() < at + 4 {
                        return Err(Malformed);
                    }
                    let length = word(body, at) as usize;
                    // Also keeps the sum below from running over.
                    if length > body.len() || body.len() < at + 4 + padded(length) {
                        return Err(Malformed);
                    }
                    if let Arg::Text { optional } = argument {
                        match length {
                            0 if *optional => {}
                            0 => return Err(Malformed),
                            _ if body[at + 4 + length - 1] != 0 => return Err(Malformed),
                            _ => {}
                        }
                    }
                    at += 4 + padded(length);
                }
                Arg::Word | Arg::Serial | Arg::Object { .. } | Arg::New => {
                    at += 4;
                    if body.len() < at {
                        return Err(Malformed);
                    }
                }
            }
        }
        // A library for OCaml, which windows out of a VM come through, sends four zeros too many for each text.
        let texts = self
            .args
            .iter()
            .filter(|argument| matches!(argument, Arg::Text { .. }));
        let rest = &body[at..];
        match rest.len() <= 4 * texts.count() && rest.iter().all(|byte| *byte == 0) {
            true => Ok(spots),
            false => Err(Malformed),
        }
    }
}

/// The text at `at`, without its closing zero. Empty for a missing one.
pub fn text(body: &[u8], at: usize) -> &[u8] {
    match word(body, at) as usize {
        0 => &[],
        length => &body[at + 4..at + 4 + length - 1],
    }
}

/// The bytes of an array at `at`.
pub fn array(body: &[u8], at: usize) -> &[u8] {
    &body[at + 4..at + 4 + word(body, at) as usize]
}

#[derive(Debug)]
pub struct Interface {
    pub name: &'static str,
    /// The newest version the proxy understands.
    pub version: u32,
    pub class: Class,
    pub requests: Box<[Message<Req>]>,
    pub events: Box<[Message<Ev>]>,
    /// Apps find it in the registry.
    pub global: bool,
}

impl Interface {
    pub fn request(&self, opcode: u16) -> Option<&Message<Req>> {
        self.requests.get(usize::from(opcode))
    }

    pub fn event(&self, opcode: u16) -> Option<&Message<Ev>> {
        self.events.get(usize::from(opcode))
    }

    /// The request that ends an object of this kind, if it can be sent at this version.
    pub fn destructor(&self, version: u32) -> Option<u16> {
        self.requests
            .iter()
            .position(|request| {
                request.destroys && request.args.is_empty() && request.since <= version
            })
            .map(|opcode| opcode as u16)
    }
}

/// All interfaces, by name.
pub struct Interfaces {
    list: Vec<Interface>,
}

impl Interfaces {
    /// Everything the proxy knows, worked out once.
    pub fn get() -> &'static Interfaces {
        static ALL: OnceLock<Interfaces> = OnceLock::new();
        ALL.get_or_init(Interfaces::new)
    }

    fn new() -> Interfaces {
        let mut list: Vec<Interface> = Vec::new();
        let mut waiting: Vec<(&'static Description, bool)> =
            vec![(core::wl_display::WlDisplay::interface(), false)];
        waiting.extend(globals().into_iter().map(|description| (description, true)));
        while let Some((description, global)) = waiting.pop() {
            if let Some(known) = list.iter_mut().find(|known| known.name == description.name) {
                known.global |= global;
                continue;
            }
            for message in description.requests.iter().chain(description.events) {
                waiting.extend(message.child_interface.map(|child| (child, false)));
            }
            list.push(interface(description, global));
        }
        list.sort_by_key(|interface| interface.name);
        Interfaces { list }
    }

    pub fn find(&self, name: &str) -> Option<&Interface> {
        let at = self
            .list
            .binary_search_by_key(&name, |interface| interface.name)
            .ok()?;
        Some(&self.list[at])
    }

    /// One that has to exist, because its name comes from the list itself or from this program.
    pub fn known(&self, name: &str) -> &Interface {
        self.find(name).unwrap_or(&self.list[0])
    }

    pub fn iter(&self) -> impl Iterator<Item = &Interface> {
        self.list.iter()
    }
}

fn interface(description: &'static Description, global: bool) -> Interface {
    Interface {
        name: description.name,
        version: description.version.min(newest(description.name)),
        class: class(description.name),
        requests: description
            .requests
            .iter()
            .map(|message| {
                convert(
                    description.name,
                    message,
                    true,
                    request(description.name, message),
                )
            })
            .collect(),
        events: description
            .events
            .iter()
            .map(|message| {
                convert(
                    description.name,
                    message,
                    false,
                    event(description.name, message.name),
                )
            })
            .collect(),
        global,
    }
}

fn convert<M>(
    interface: &'static str,
    message: &'static MessageDesc,
    is_request: bool,
    means: M,
) -> Message<M> {
    let mut objects = message.arg_interfaces.iter();
    let serial = serial(interface, message.name, is_request);
    let args: Box<[Arg]> = message
        .signature
        .iter()
        .enumerate()
        .map(|(at, kind)| match kind {
            ArgumentType::Uint if serial == Some(at) => Arg::Serial,
            ArgumentType::Int | ArgumentType::Uint | ArgumentType::Fixed => Arg::Word,
            ArgumentType::Str(optional) => Arg::Text {
                optional: *optional == AllowNull::Yes,
            },
            ArgumentType::Array => Arg::Bytes,
            ArgumentType::Object(optional) => Arg::Object {
                optional: *optional == AllowNull::Yes,
                interface: objects
                    .next()
                    .map(|one| one.name)
                    .filter(|name| !name.starts_with('<')),
            },
            ArgumentType::NewId => Arg::New,
            ArgumentType::Fd => Arg::Fd,
        })
        .collect();
    Message {
        name: message.name,
        since: message.since,
        destroys: message.is_destructor,
        child: message.child_interface.map(|child| child.name),
        means,
        has_fd: args.contains(&Arg::Fd),
        plain: args
            .iter()
            .all(|arg| matches!(arg, Arg::Word | Arg::Text { .. } | Arg::Bytes)),
        args,
    }
}

/// What apps find in the registry, if the compositor has it.
fn globals() -> Vec<&'static Description> {
    vec![
        core::wl_compositor::WlCompositor::interface(),
        core::wl_subcompositor::WlSubcompositor::interface(),
        core::wl_shm::WlShm::interface(),
        core::wl_seat::WlSeat::interface(),
        core::wl_output::WlOutput::interface(),
        core::wl_data_device_manager::WlDataDeviceManager::interface(),
        core::wl_fixes::WlFixes::interface(),
        xdg::shell::client::xdg_wm_base::XdgWmBase::interface(),
        xdg::decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1::interface(),
        xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1::interface(),
        xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1::interface(),
        xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1::interface(),
        xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1::interface(),
        xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1::interface(),
        xdg::toplevel_drag::v1::client::xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1::interface(),
        xdg::system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1::interface(),
        xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2::interface(),
        xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2::interface(),
        server_decoration::client::org_kde_kwin_server_decoration_manager::OrgKdeKwinServerDecorationManager::interface(
        ),
        wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1::interface(),
        wp::viewporter::client::wp_viewporter::WpViewporter::interface(),
        wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1::interface(),
        wp::presentation_time::client::wp_presentation::WpPresentation::interface(),
        wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1::interface(
        ),
        wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1::interface(),
        wp::alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1::interface(),
        wp::content_type::v1::client::wp_content_type_manager_v1::WpContentTypeManagerV1::interface(),
        wp::tearing_control::v1::client::wp_tearing_control_manager_v1::WpTearingControlManagerV1::interface(),
        wp::fifo::v1::client::wp_fifo_manager_v1::WpFifoManagerV1::interface(),
        wp::commit_timing::v1::client::wp_commit_timing_manager_v1::WpCommitTimingManagerV1::interface(),
        wp::pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1::interface(),
        wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1::interface(),
        wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1::interface(),
        wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1::interface(),
        wp::tablet::zv2::client::zwp_tablet_manager_v2::ZwpTabletManagerV2::interface(),
        wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3::interface(),
        zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2::interface(),
        zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1::interface(),
        wp::primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1::interface(),
        wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1::interface(),
        wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1::interface(),
        ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1::interface(),
        ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1::interface(),
        data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1::interface(),
    ]
}

/// The newest version of an interface whose every message is dealt with below.
fn newest(interface: &str) -> u32 {
    match interface {
        // Version 7 adds `wl_surface.get_release`.
        "wl_compositor" | "wl_surface" | "wl_region" => 6,
        // Version 6 lets planes name a device for sampling.
        "zwp_linux_dmabuf_v1" | "zwp_linux_buffer_params_v1" | "zwp_linux_dmabuf_feedback_v1" => 5,
        _ => u32::MAX,
    }
}

fn class(interface: &str) -> Class {
    match interface {
        "wl_display" => Class::Display,
        "wl_registry" => Class::Registry,
        "wl_fixes" => Class::Fixes,
        "wl_callback" => Class::Callback,
        "wp_presentation_feedback" => Class::Feedback,
        "wl_region" => Class::Region,
        "wl_shm_pool" => Class::Pool,
        "wl_buffer" => Class::Buffer,
        "zwp_linux_buffer_params_v1" => Class::Planes,
        "wl_surface" => Class::Surface,
        "wl_subsurface" => Class::Subsurface,
        "xdg_surface" => Class::XdgSurface,
        "xdg_toplevel" => Class::Toplevel,
        "xdg_popup" => Class::Popup,
        "wl_seat" => Class::Seat,
        "wl_output" => Class::Output,
        "wl_pointer" => Class::Pointer,
        "wl_keyboard" => Class::Keyboard,
        "wl_touch" => Class::Touch,
        "zwp_pointer_gesture_swipe_v1"
        | "zwp_pointer_gesture_pinch_v1"
        | "zwp_pointer_gesture_hold_v1" => Class::Gesture,
        "wl_data_device" | "zwp_primary_selection_device_v1" => Class::DataDevice,
        "ext_data_control_device_v1" | "zwlr_data_control_device_v1" => Class::ControlDevice,
        "wl_data_source"
        | "zwp_primary_selection_source_v1"
        | "ext_data_control_source_v1"
        | "zwlr_data_control_source_v1" => Class::Source,
        "zwp_text_input_v3" => Class::TextInput,
        "zwp_input_method_v2" => Class::InputMethod,
        "xdg_activation_token_v1" => Class::Token,
        "xdg_toplevel_icon_v1" => Class::Icon,
        "wp_fractional_scale_v1" => Class::FractionalScale,
        "wp_cursor_shape_device_v1" => Class::CursorShape,
        "zwp_locked_pointer_v1" | "zwp_confined_pointer_v1" => Class::Constraint,
        "ext_idle_notification_v1" => Class::IdleNotification,
        "zwp_keyboard_shortcuts_inhibitor_v1" => Class::Inhibitor,
        "zwp_tablet_v2" => Class::Tablet,
        "zwp_tablet_tool_v2" => Class::TabletTool,
        "zwp_tablet_pad_v2" => Class::TabletPad,
        "wl_data_offer"
        | "zwp_primary_selection_offer_v1"
        | "ext_data_control_offer_v1"
        | "zwlr_data_control_offer_v1"
        | "zwp_tablet_pad_group_v2"
        | "zwp_tablet_pad_ring_v2"
        | "zwp_tablet_pad_strip_v2"
        | "zwp_tablet_pad_dial_v2"
        | "xdg_toplevel_drag_v1"
        | "zxdg_exported_v2"
        | "zxdg_imported_v2" => Class::Passing,
        _ => Class::Plain,
    }
}

fn request(interface: &str, message: &'static MessageDesc) -> Req {
    match (interface, message.name) {
        ("wl_display", "sync") => Req::Sync,
        ("wl_display", "get_registry") => Req::GetRegistry,
        ("wl_registry", "bind") => Req::Bind,
        ("wl_fixes", "destroy_registry") => Req::DestroyRegistry,
        ("wl_fixes", "ack_global_remove") => Req::AckGlobalRemove,

        ("wl_shm_pool", "create_buffer")
        | ("wp_single_pixel_buffer_manager_v1", "create_u32_rgba_buffer")
        | ("zwp_linux_buffer_params_v1", "create_immed") => Req::CreateBuffer,
        ("wl_shm_pool", "resize") => Req::ResizePool,
        ("zwp_linux_buffer_params_v1", "add") => Req::AddPlane,
        ("zwp_linux_buffer_params_v1", "create") => Req::CreateFromPlanes,
        ("wl_region", "add") => Req::AddRectangle,
        ("wl_region", "subtract") => Req::SubtractRectangle,

        ("wl_surface", "attach") => Req::Attach,
        ("wl_surface", "damage" | "offset") => Req::Damage,
        ("wl_surface", "damage_buffer") => Req::DamageBuffer,
        ("wl_surface", "frame") => Req::Frame,
        ("wl_surface", "commit") => Req::Commit,
        ("wl_surface", "set_opaque_region") => Req::OnCommit(0),
        ("wl_surface", "set_input_region") => Req::OnCommit(1),
        ("wl_surface", "set_buffer_transform") => Req::OnCommit(2),
        ("wl_surface", "set_buffer_scale") => Req::OnCommit(3),
        ("wp_viewport", "set_source") => Req::OnCommit(0),
        ("wp_viewport", "set_destination") => Req::OnCommit(1),
        ("wp_alpha_modifier_surface_v1", "set_multiplier") => Req::OnCommit(0),
        ("wp_content_type_v1", "set_content_type") => Req::OnCommit(0),
        ("wp_tearing_control_v1", "set_presentation_hint") => Req::OnCommit(0),
        ("xdg_surface", "set_window_geometry") => Req::OnCommit(0),
        // Both of these take effect with the parent's commit.
        ("wl_subsurface", "set_position") => Req::OnCommit(0),
        ("wl_subsurface", "place_above") => Req::PlaceAbove,
        ("wl_subsurface", "place_below") => Req::PlaceBelow,
        ("wl_subsurface", "set_sync" | "set_desync") => Req::Keep(1),

        ("xdg_surface", "ack_configure") => Req::AckConfigure,
        ("xdg_toplevel", "set_parent") => Req::Keep(0),
        ("xdg_toplevel", "set_title") => Req::Keep(1),
        ("xdg_toplevel", "set_app_id") => Req::Keep(2),
        ("xdg_toplevel", "set_max_size") => Req::Keep(3),
        ("xdg_toplevel", "set_min_size") => Req::Keep(4),
        ("xdg_toplevel", "set_maximized") => Req::SetMaximized(true),
        ("xdg_toplevel", "unset_maximized") => Req::SetMaximized(false),
        ("xdg_toplevel", "set_fullscreen") => Req::SetFullscreen(true),
        ("xdg_toplevel", "unset_fullscreen") => Req::SetFullscreen(false),
        ("xdg_toplevel_tag_manager_v1", "set_toplevel_tag") => Req::KeepForWindow(0),
        ("xdg_toplevel_tag_manager_v1", "set_toplevel_description") => Req::KeepForWindow(1),
        ("xdg_toplevel_icon_manager_v1", "set_icon") => Req::SetIcon,
        ("xdg_toplevel_icon_v1", "set_name") => Req::IconName,
        ("xdg_toplevel_icon_v1", "add_buffer") => Req::IconBuffer,
        ("xdg_dialog_v1", "set_modal" | "unset_modal") => Req::Keep(0),
        ("zxdg_toplevel_decoration_v1", "set_mode" | "unset_mode") => Req::Keep(0),
        ("org_kde_kwin_server_decoration", "request_mode") => Req::Keep(0),
        ("xdg_popup", "grab") => Req::GrabPopup,

        ("xdg_positioner", "set_size") => Req::Keep(1),
        ("xdg_positioner", "set_anchor_rect") => Req::Keep(2),
        ("xdg_positioner", "set_anchor") => Req::Keep(3),
        ("xdg_positioner", "set_gravity") => Req::Keep(4),
        ("xdg_positioner", "set_constraint_adjustment") => Req::Keep(5),
        ("xdg_positioner", "set_offset") => Req::Keep(6),
        ("xdg_positioner", "set_reactive") => Req::Keep(7),
        ("xdg_positioner", "set_parent_size") => Req::Keep(8),

        ("wl_data_device", "start_drag") => Req::StartDrag,
        ("wl_data_device" | "zwp_primary_selection_device_v1", "set_selection") => {
            Req::SetSelection
        }
        ("ext_data_control_device_v1" | "zwlr_data_control_device_v1", "set_selection") => {
            Req::ControlSelection(0)
        }
        ("ext_data_control_device_v1" | "zwlr_data_control_device_v1", "set_primary_selection") => {
            Req::ControlSelection(1)
        }
        (
            "wl_data_source"
            | "zwp_primary_selection_source_v1"
            | "ext_data_control_source_v1"
            | "zwlr_data_control_source_v1",
            "offer",
        ) => Req::Collect,
        ("wl_data_source", "set_actions") => Req::Keep(0),

        ("zwp_text_input_v3", "commit") => Req::CommitText,
        ("zwp_input_method_v2", "commit") => Req::CommitInputMethod,
        ("zwp_virtual_keyboard_v1", "keymap") => Req::Keep(0),
        ("xdg_activation_token_v1", "set_app_id") => Req::Keep(0),
        ("xdg_activation_token_v1", "set_surface") => Req::Keep(1),
        ("xdg_activation_token_v1", "commit") => Req::CommitToken,
        ("zwp_locked_pointer_v1", "set_cursor_position_hint") => Req::OnCommit(0),
        ("zwp_locked_pointer_v1" | "zwp_confined_pointer_v1", "set_region") => Req::OnCommit(1),
        ("wp_presentation", "feedback") => Req::Feedback,
        _ if message.child_interface.is_some() => Req::Create,
        _ => Req::Pass,
    }
}

fn event(interface: &str, message: &str) -> Ev {
    match (interface, message) {
        ("wl_display", "error") => Ev::Error,
        ("wl_display", "delete_id") => Ev::DeleteId,
        ("wl_registry", "global") => Ev::Global,
        ("wl_registry", "global_remove") => Ev::GlobalRemove,
        ("wl_shm", "format")
        | ("zwp_linux_dmabuf_v1", "format" | "modifier")
        | ("xdg_toplevel_icon_manager_v1", "icon_size" | "done") => Ev::ToldOnce,
        ("wl_buffer", "release") => Ev::ReleaseBuffer,
        ("zwp_linux_buffer_params_v1", "created" | "failed") => Ev::PlanesDone,
        ("wl_surface", "enter") => Ev::EnterOutput,
        ("wl_surface", "leave") => Ev::LeaveOutput,
        ("wl_surface", "preferred_buffer_scale") => Ev::PreferredScale,
        ("wl_surface", "preferred_buffer_transform") => Ev::PreferredTransform,
        ("wp_fractional_scale_v1", "preferred_scale") => Ev::PreferredFraction,
        ("wl_seat", "capabilities") => Ev::Capabilities,
        ("wl_output", "name") => Ev::OutputName,
        ("wl_pointer", "enter") => Ev::PointerEnter,
        ("wl_pointer", "leave") => Ev::PointerLeave,
        ("wl_pointer", "motion" | "button" | "axis") => Ev::PointerPart,
        ("wl_pointer", "axis_discrete") => Ev::AxisDiscrete,
        ("wl_keyboard", "enter") => Ev::KeyboardEnter,
        ("wl_keyboard", "leave") => Ev::KeyboardLeave,
        ("wl_touch", "down") => Ev::TouchDown,
        ("wl_touch", "up" | "cancel") => Ev::TouchFinished,
        ("xdg_toplevel", "configure") => Ev::ConfigureWindow,
        ("xdg_surface", "configure") => Ev::ConfigureSurface,
        (_, "cancelled") => Ev::Cancelled,
        ("wl_data_device", "enter") => Ev::DragEnter,
        ("wl_data_device", "leave" | "drop") => Ev::DragLeave,
        ("wl_data_device" | "zwp_primary_selection_device_v1", "selection") => Ev::Selection,
        ("ext_data_control_device_v1" | "zwlr_data_control_device_v1", "selection") => {
            Ev::ControlSelection(0)
        }
        ("ext_data_control_device_v1" | "zwlr_data_control_device_v1", "primary_selection") => {
            Ev::ControlSelection(1)
        }
        ("xdg_activation_token_v1", "done") => Ev::TokenDone,
        ("zwp_text_input_v3", "enter") => Ev::TextEnter,
        ("zwp_text_input_v3", "leave") => Ev::TextLeave,
        ("zwp_text_input_v3", "done") => Ev::TextDone,
        ("zwp_text_input_v3", "action") => Ev::TextAction,
        ("zwp_input_method_v2", "activate") => Ev::InputMethodOn,
        ("zwp_input_method_v2", "deactivate") => Ev::InputMethodOff,
        ("zwp_input_method_v2", "done") => Ev::InputMethodDone,
        ("zwp_locked_pointer_v1", "locked")
        | ("zwp_confined_pointer_v1", "confined")
        | ("ext_idle_notification_v1", "idled")
        | ("zwp_keyboard_shortcuts_inhibitor_v1", "active") => Ev::On,
        ("zwp_locked_pointer_v1", "unlocked")
        | ("zwp_confined_pointer_v1", "unconfined")
        | ("ext_idle_notification_v1", "resumed")
        | ("zwp_keyboard_shortcuts_inhibitor_v1", "inactive") => Ev::Off,
        (
            "zwp_pointer_gesture_swipe_v1"
            | "zwp_pointer_gesture_pinch_v1"
            | "zwp_pointer_gesture_hold_v1",
            "begin",
        ) => Ev::GestureBegin,
        (
            "zwp_pointer_gesture_swipe_v1"
            | "zwp_pointer_gesture_pinch_v1"
            | "zwp_pointer_gesture_hold_v1",
            "end",
        ) => Ev::GestureEnd,
        ("zwp_tablet_tool_v2", "proximity_in") => Ev::ToolIn,
        ("zwp_tablet_tool_v2", "proximity_out") => Ev::ToolOut,
        ("zwp_tablet_tool_v2", "down") => Ev::ToolDown,
        ("zwp_tablet_tool_v2", "up") => Ev::ToolUp,
        ("zwp_tablet_pad_v2", "enter") => Ev::PadEnter,
        ("zwp_tablet_pad_v2", "leave") => Ev::PadLeave,
        _ => Ev::Pass,
    }
}

/// Which argument is a serial. The descriptions call them all numbers.
///
/// The counters of `zwp_text_input_v3` and `zwp_input_method_v2` are called serials too, but count commits instead.
fn serial(interface: &str, message: &str, is_request: bool) -> Option<usize> {
    let at = if is_request {
        match (interface, message) {
            ("wl_pointer" | "zwp_tablet_tool_v2", "set_cursor") => 0,
            ("wl_data_offer", "accept") => 0,
            ("wl_data_device", "start_drag") => 3,
            ("wl_data_device" | "zwp_primary_selection_device_v1", "set_selection") => 1,
            ("xdg_wm_base", "pong") => 0,
            ("xdg_surface", "ack_configure") => 0,
            ("xdg_positioner", "set_parent_configure") => 0,
            ("xdg_toplevel", "show_window_menu" | "move" | "resize") => 1,
            ("xdg_popup", "grab") => 1,
            ("zwp_tablet_pad_v2", "set_feedback") => 2,
            (
                "zwp_tablet_pad_ring_v2" | "zwp_tablet_pad_strip_v2" | "zwp_tablet_pad_dial_v2",
                "set_feedback",
            ) => 1,
            ("wp_cursor_shape_device_v1", "set_shape") => 0,
            ("xdg_activation_token_v1", "set_serial") => 0,
            ("wp_pointer_warp_v1", "warp_pointer") => 4,
            _ => return None,
        }
    } else {
        match (interface, message) {
            ("wl_pointer", "enter" | "leave" | "button") => 0,
            ("wl_keyboard", "enter" | "leave" | "key" | "modifiers") => 0,
            ("wl_touch", "down" | "up") => 0,
            ("wl_data_device", "enter") => 0,
            ("xdg_wm_base", "ping") => 0,
            ("xdg_surface", "configure") => 0,
            ("zwp_tablet_tool_v2", "proximity_in" | "down" | "button") => 0,
            ("zwp_tablet_pad_v2", "enter" | "leave") => 0,
            ("zwp_tablet_pad_group_v2", "mode_switch") => 1,
            (
                "zwp_pointer_gesture_swipe_v1"
                | "zwp_pointer_gesture_pinch_v1"
                | "zwp_pointer_gesture_hold_v1",
                "begin" | "end",
            ) => 0,
            ("zwp_input_method_keyboard_grab_v2", "key" | "modifiers") => 0,
            _ => return None,
        }
    };
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opcode(interface: &str, name: &str, is_request: bool) -> u16 {
        let interface = Interfaces::get().find(interface).expect(interface);
        let at = if is_request {
            interface
                .requests
                .iter()
                .position(|message| message.name == name)
        } else {
            interface
                .events
                .iter()
                .position(|message| message.name == name)
        };
        at.unwrap_or_else(|| panic!("{}.{name}", interface.name)) as u16
    }

    #[test]
    fn the_opcodes_are_those_of_the_descriptions() {
        let requests = [
            (op::DISPLAY_SYNC, "wl_display", "sync"),
            (op::DISPLAY_GET_REGISTRY, "wl_display", "get_registry"),
            (op::REGISTRY_BIND, "wl_registry", "bind"),
            (
                op::COMPOSITOR_CREATE_REGION,
                "wl_compositor",
                "create_region",
            ),
            (op::REGION_DESTROY, "wl_region", "destroy"),
            (op::REGION_ADD, "wl_region", "add"),
            (op::REGION_SUBTRACT, "wl_region", "subtract"),
            (op::SHM_CREATE_POOL, "wl_shm", "create_pool"),
            (op::POOL_CREATE_BUFFER, "wl_shm_pool", "create_buffer"),
            (op::POOL_DESTROY, "wl_shm_pool", "destroy"),
            (op::BUFFER_DESTROY, "wl_buffer", "destroy"),
            (
                op::PIXEL_CREATE_BUFFER,
                "wp_single_pixel_buffer_manager_v1",
                "create_u32_rgba_buffer",
            ),
            (
                op::DMABUF_CREATE_PARAMS,
                "zwp_linux_dmabuf_v1",
                "create_params",
            ),
            (op::PARAMS_DESTROY, "zwp_linux_buffer_params_v1", "destroy"),
            (op::PARAMS_ADD, "zwp_linux_buffer_params_v1", "add"),
            (op::PARAMS_CREATE, "zwp_linux_buffer_params_v1", "create"),
            (
                op::PARAMS_CREATE_IMMED,
                "zwp_linux_buffer_params_v1",
                "create_immed",
            ),
            (op::SURFACE_ATTACH, "wl_surface", "attach"),
            (op::SURFACE_DAMAGE, "wl_surface", "damage"),
            (op::SURFACE_FRAME, "wl_surface", "frame"),
            (op::SURFACE_COMMIT, "wl_surface", "commit"),
            (op::SURFACE_DAMAGE_BUFFER, "wl_surface", "damage_buffer"),
            (op::SUBSURFACE_PLACE_ABOVE, "wl_subsurface", "place_above"),
            (op::SUBSURFACE_PLACE_BELOW, "wl_subsurface", "place_below"),
            (
                op::XDG_SURFACE_ACK_CONFIGURE,
                "xdg_surface",
                "ack_configure",
            ),
            (op::TOPLEVEL_SET_MAXIMIZED, "xdg_toplevel", "set_maximized"),
            (
                op::TOPLEVEL_SET_FULLSCREEN,
                "xdg_toplevel",
                "set_fullscreen",
            ),
            (op::SEAT_GET_POINTER, "wl_seat", "get_pointer"),
            (
                op::SHAPE_GET_POINTER,
                "wp_cursor_shape_manager_v1",
                "get_pointer",
            ),
            (
                op::DATA_DEVICE_SET_SELECTION,
                "wl_data_device",
                "set_selection",
            ),
            (
                op::PRIMARY_SET_SELECTION,
                "zwp_primary_selection_device_v1",
                "set_selection",
            ),
            (
                op::CONTROL_SET_SELECTION,
                "ext_data_control_device_v1",
                "set_selection",
            ),
            (
                op::CONTROL_SET_SELECTION,
                "zwlr_data_control_device_v1",
                "set_selection",
            ),
            (
                op::CONTROL_SET_PRIMARY,
                "ext_data_control_device_v1",
                "set_primary_selection",
            ),
            (
                op::CONTROL_SET_PRIMARY,
                "zwlr_data_control_device_v1",
                "set_primary_selection",
            ),
            (op::TOKEN_COMMIT, "xdg_activation_token_v1", "commit"),
            (
                op::ICON_MANAGER_CREATE_ICON,
                "xdg_toplevel_icon_manager_v1",
                "create_icon",
            ),
            (
                op::ICON_MANAGER_SET_ICON,
                "xdg_toplevel_icon_manager_v1",
                "set_icon",
            ),
            (op::ICON_DESTROY, "xdg_toplevel_icon_v1", "destroy"),
            (op::ICON_SET_NAME, "xdg_toplevel_icon_v1", "set_name"),
            (op::ICON_ADD_BUFFER, "xdg_toplevel_icon_v1", "add_buffer"),
        ];
        for (number, interface, name) in requests {
            assert_eq!(number, opcode(interface, name, true), "{interface}.{name}");
        }
        let events = [
            (op::DISPLAY_ERROR, "wl_display", "error"),
            (op::DISPLAY_DELETE_ID, "wl_display", "delete_id"),
            (op::REGISTRY_GLOBAL, "wl_registry", "global"),
            (op::REGISTRY_GLOBAL_REMOVE, "wl_registry", "global_remove"),
            (op::BUFFER_RELEASE, "wl_buffer", "release"),
            (op::PARAMS_FAILED, "zwp_linux_buffer_params_v1", "failed"),
            (op::SURFACE_LEAVE, "wl_surface", "leave"),
            (op::POPUP_DONE, "xdg_popup", "popup_done"),
            (op::POINTER_LEAVE, "wl_pointer", "leave"),
            (op::POINTER_FRAME, "wl_pointer", "frame"),
            (op::POINTER_AXIS_VALUE120, "wl_pointer", "axis_value120"),
            (op::KEYBOARD_LEAVE, "wl_keyboard", "leave"),
            (op::TOUCH_CANCEL, "wl_touch", "cancel"),
            (op::DATA_DEVICE_LEAVE, "wl_data_device", "leave"),
            (op::DATA_DEVICE_SELECTION, "wl_data_device", "selection"),
            (op::DATA_SOURCE_CANCELLED, "wl_data_source", "cancelled"),
            (
                op::PRIMARY_SELECTION,
                "zwp_primary_selection_device_v1",
                "selection",
            ),
            (
                op::PRIMARY_SOURCE_CANCELLED,
                "zwp_primary_selection_source_v1",
                "cancelled",
            ),
            (
                op::CONTROL_SELECTION,
                "ext_data_control_device_v1",
                "selection",
            ),
            (
                op::CONTROL_SELECTION,
                "zwlr_data_control_device_v1",
                "selection",
            ),
            (
                op::CONTROL_PRIMARY_SELECTION,
                "ext_data_control_device_v1",
                "primary_selection",
            ),
            (
                op::CONTROL_PRIMARY_SELECTION,
                "zwlr_data_control_device_v1",
                "primary_selection",
            ),
            (
                op::CONTROL_SOURCE_CANCELLED,
                "ext_data_control_source_v1",
                "cancelled",
            ),
            (
                op::CONTROL_SOURCE_CANCELLED,
                "zwlr_data_control_source_v1",
                "cancelled",
            ),
            (op::CALLBACK_DONE, "wl_callback", "done"),
            (op::TOKEN_DONE, "xdg_activation_token_v1", "done"),
            (
                op::FEEDBACK_DISCARDED,
                "wp_presentation_feedback",
                "discarded",
            ),
            (op::TEXT_INPUT_LEAVE, "zwp_text_input_v3", "leave"),
            (
                op::INPUT_METHOD_DEACTIVATE,
                "zwp_input_method_v2",
                "deactivate",
            ),
            (op::INPUT_METHOD_DONE, "zwp_input_method_v2", "done"),
            (op::LOCKED_UNLOCKED, "zwp_locked_pointer_v1", "unlocked"),
            (op::LOCKED_UNLOCKED, "zwp_confined_pointer_v1", "unconfined"),
            (op::IDLE_RESUMED, "ext_idle_notification_v1", "resumed"),
            (
                op::INHIBITOR_INACTIVE,
                "zwp_keyboard_shortcuts_inhibitor_v1",
                "inactive",
            ),
            (op::IMPORTED_DESTROYED, "zxdg_imported_v2", "destroyed"),
            (op::TOOL_REMOVED, "zwp_tablet_tool_v2", "removed"),
            (
                op::TOOL_PROXIMITY_OUT,
                "zwp_tablet_tool_v2",
                "proximity_out",
            ),
            (op::TOOL_UP, "zwp_tablet_tool_v2", "up"),
            (op::TOOL_FRAME, "zwp_tablet_tool_v2", "frame"),
            (op::TABLET_REMOVED, "zwp_tablet_v2", "removed"),
            (op::PAD_LEAVE, "zwp_tablet_pad_v2", "leave"),
            (op::PAD_REMOVED, "zwp_tablet_pad_v2", "removed"),
        ];
        for (number, interface, name) in events {
            assert_eq!(number, opcode(interface, name, false), "{interface}.{name}");
        }
    }

    /// The code relies on these. A new version of a protocol that breaks one has to be looked at first.
    #[test]
    fn the_descriptions_have_the_shape_the_proxy_relies_on() {
        for interface in Interfaces::get().iter() {
            let requests = interface
                .requests
                .iter()
                .map(|m| (m.name, &m.args, m.child, m.since));
            let events = interface
                .events
                .iter()
                .map(|m| (m.name, &m.args, m.child, m.since));
            for (name, args, child, since) in requests.chain(events) {
                let place = format!("{}.{name}", interface.name);
                assert!(
                    args.len() <= MOST_ARGUMENTS,
                    "{place} has too many arguments"
                );
                let count =
                    |wanted: fn(&Arg) -> bool| args.iter().filter(|arg| wanted(arg)).count();
                assert!(
                    count(|arg| matches!(arg, Arg::Fd)) <= 1,
                    "{place} has two descriptors"
                );
                assert!(
                    count(|arg| matches!(arg, Arg::New)) <= 1,
                    "{place} makes two objects"
                );
                assert_eq!(
                    count(|arg| matches!(arg, Arg::New)) == 1,
                    child.is_some() || place == "wl_registry.bind"
                );
                for arg in args {
                    if let Arg::Object {
                        interface: Some(name),
                        ..
                    } = arg
                    {
                        assert!(
                            Interfaces::get().find(name).is_some(),
                            "{place} names {name}, which is unknown"
                        );
                    }
                    if let Arg::Object {
                        interface: None, ..
                    } = arg
                    {
                        assert_eq!(place, "wl_display.error");
                    }
                }
                assert!(since >= 1);
            }
        }
    }

    /// The proxy passes on such requests without looking for anything in them.
    #[test]
    fn requests_that_destroy_have_no_arguments() {
        for interface in Interfaces::get().iter() {
            for request in interface.requests.iter().filter(|request| request.destroys) {
                assert!(
                    request.args.is_empty(),
                    "{}.{}",
                    interface.name,
                    request.name
                );
            }
        }
    }

    /// The generated descriptions have lost the names of arguments, so nothing here can find a serial that is missing
    /// from the table. The number was compared with the protocol files: 46 arguments called `serial`, without the
    /// counters of text input and input methods. Look there again when this fails.
    #[test]
    fn serials_are_words_where_the_table_says_so() {
        let mut found = 0;
        for interface in Interfaces::get().iter() {
            for (name, args, is_request) in interface
                .requests
                .iter()
                .map(|m| (m.name, &m.args, true))
                .chain(interface.events.iter().map(|m| (m.name, &m.args, false)))
            {
                if let Some(at) = serial(interface.name, name, is_request) {
                    assert_eq!(args[at], Arg::Serial, "{}.{name}", interface.name);
                    found += 1;
                }
            }
        }
        assert_eq!(found, 46);
    }

    #[test]
    fn broken_messages_are_noticed() {
        let title = Interfaces::get()
            .known("xdg_toplevel")
            .request(2)
            .expect("set_title");
        assert_eq!(title.name, "set_title");
        let text = |length: u32, bytes: &[u8]| [&length.to_ne_bytes()[..], bytes].concat();
        assert!(title.spots(&text(4, b"abc\0")).is_ok());
        assert!(title.spots(&text(3, b"ab\0\0")).is_ok());
        assert!(title.spots(&text(4, b"abc\0\0\0\0\0")).is_ok());
        for broken in [
            text(4, b"abcd"),
            text(0, b""),
            text(5, b"abc\0"),
            text(u32::MAX, b"abc\0"),
            text(4, b"abc\0more"),
            text(4, b"abc\0\0\0\0\0\0\0\0\0"),
            vec![],
            vec![1, 2],
        ] {
            assert!(title.spots(&broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn what_apps_can_find() {
        let offered: Vec<&str> = Interfaces::get()
            .iter()
            .filter(|interface| interface.global)
            .map(|interface| interface.name)
            .collect();
        for name in [
            "wl_compositor",
            "xdg_wm_base",
            "wl_shm",
            "zwp_linux_dmabuf_v1",
            "wl_seat",
            "wl_fixes",
        ] {
            assert!(offered.contains(&name), "{name}");
        }
        for name in [
            "zwlr_layer_shell_v1",
            "ext_session_lock_manager_v1",
            "wp_security_context_manager_v1",
            "wp_linux_drm_syncobj_manager_v1",
            "ext_image_copy_capture_manager_v1",
            OWN_PROTOCOL,
        ] {
            assert!(Interfaces::get().find(name).is_none(), "{name} is private");
        }
        assert_eq!(Interfaces::get().known("wl_compositor").version, 6);
    }
}
