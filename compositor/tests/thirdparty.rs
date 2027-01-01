//! What third-party apps expect, over the real wire: activation, input methods, held pointers, sharing a screen, X11.

mod common;

use std::{
    io::Read,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixListener,
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::{
    app::{App, Notes, Seen},
    part::{Anchor, Layer, Part, Spot},
    *,
};
use doma_compositor::{
    notice::Notice,
    options::{Listen, Options},
    picture::Picture,
    seat::{Input, LEFT},
    thirdparty::{capture::identifier, tablet::Pen},
};
use smithay::{
    backend::input::{TabletToolCapabilities, TabletToolDescriptor, TabletToolType},
    input::tablet::{TabletDescriptor, tool::AxisFrame},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child,
    protocol::{wl_buffer, wl_shm},
};
use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
            ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
        },
        idle_notify::v1::client::{
            ext_idle_notification_v1::{self, ExtIdleNotificationV1},
            ext_idle_notifier_v1::ExtIdleNotifierV1,
        },
        image_capture_source::v1::client::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::{
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options as Copying},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
    },
    wp::{
        idle_inhibit::zv1::client::{
            zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
            zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        },
        keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
            zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
        },
        pointer_constraints::zv1::client::{
            zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
            zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
        },
        pointer_gestures::zv1::client::{
            zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
            zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
        },
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
            zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
        },
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
        tablet::zv2::client::{
            zwp_tablet_manager_v2::ZwpTabletManagerV2,
            zwp_tablet_pad_v2::ZwpTabletPadV2,
            zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
            zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
            zwp_tablet_v2::ZwpTabletV2,
        },
        text_input::zv3::client::{
            zwp_text_input_manager_v3::ZwpTextInputManagerV3,
            zwp_text_input_v3::{self, ZwpTextInputV3},
        },
    },
    xdg::{
        activation::v1::client::{
            xdg_activation_token_v1::{self, XdgActivationTokenV1},
            xdg_activation_v1::XdgActivationV1,
        },
        foreign::zv2::client::{
            zxdg_exported_v2::{self, ZxdgExportedV2},
            zxdg_exporter_v2::ZxdgExporterV2,
            zxdg_imported_v2::ZxdgImportedV2,
            zxdg_importer_v2::ZxdgImporterV2,
        },
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_icon::v1::client::{
            xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
            xdg_toplevel_icon_v1::XdgToplevelIconV1,
        },
    },
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::{self, ZwpInputMethodV2},
        zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
    },
    zwp_virtual_keyboard_v1::client::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    },
};

/// Writes down what a protocol says, in a few words of the test's own.
macro_rules! notes {
    ($interface:ty, |$event:ident| $words:expr) => {
        impl Dispatch<$interface, ()> for Notes {
            fn event(
                notes: &mut Self,
                _: &$interface,
                $event: <$interface as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let words: Option<String> = $words;
                notes.seen.extend(words.map(Seen::Other));
            }
        }
    };
}

notes!(XdgActivationTokenV1, |event| match event {
    xdg_activation_token_v1::Event::Done { token } => Some(format!("token {token}")),
    _ => None,
});
notes!(ExtIdleNotificationV1, |event| match event {
    ext_idle_notification_v1::Event::Idled => Some("idle".into()),
    ext_idle_notification_v1::Event::Resumed => Some("back".into()),
    _ => None,
});
notes!(ZwpKeyboardShortcutsInhibitorV1, |event| match event {
    zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => Some("every key".into()),
    zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => Some("no shortcuts".into()),
    _ => None,
});
notes!(ZwpLockedPointerV1, |event| match event {
    zwp_locked_pointer_v1::Event::Locked => Some("held".into()),
    zwp_locked_pointer_v1::Event::Unlocked => Some("free".into()),
    _ => None,
});
notes!(ZwpConfinedPointerV1, |event| match event {
    zwp_confined_pointer_v1::Event::Confined => Some("held".into()),
    zwp_confined_pointer_v1::Event::Unconfined => Some("free".into()),
    _ => None,
});
notes!(ZwpRelativePointerV1, |event| match event {
    zwp_relative_pointer_v1::Event::RelativeMotion {
        dx, dy, dx_unaccel, ..
    } => Some(format!("by {dx} {dy} ({dx_unaccel})")),
    _ => None,
});
notes!(ZwpPointerGesturePinchV1, |event| match event {
    zwp_pointer_gesture_pinch_v1::Event::Begin { fingers, .. } =>
        Some(format!("pinch with {fingers}")),
    zwp_pointer_gesture_pinch_v1::Event::Update { scale, .. } => Some(format!("pinch to {scale}")),
    zwp_pointer_gesture_pinch_v1::Event::End { cancelled, .. } =>
        Some(format!("pinch over {cancelled}")),
    _ => None,
});
notes!(ZwpTextInputV3, |event| match event {
    zwp_text_input_v3::Event::Enter { .. } => Some("text enters".into()),
    zwp_text_input_v3::Event::Leave { .. } => Some("text leaves".into()),
    zwp_text_input_v3::Event::PreeditString { text, .. } =>
        Some(format!("draft {}", text.unwrap_or_default())),
    zwp_text_input_v3::Event::CommitString { text } =>
        Some(format!("text {}", text.unwrap_or_default())),
    zwp_text_input_v3::Event::Done { .. } => Some("text done".into()),
    _ => None,
});
notes!(ZwpInputMethodV2, |event| match event {
    zwp_input_method_v2::Event::Activate => Some("write".into()),
    zwp_input_method_v2::Event::Deactivate => Some("stop writing".into()),
    zwp_input_method_v2::Event::SurroundingText { text, .. } => Some(format!("around {text}")),
    zwp_input_method_v2::Event::Unavailable => Some("taken".into()),
    zwp_input_method_v2::Event::Done => Some("done".into()),
    _ => None,
});
notes!(ZwpInputMethodKeyboardGrabV2, |event| match event {
    zwp_input_method_keyboard_grab_v2::Event::Key { key, state, .. } => {
        Some(format!("key {key} {}", u32::from(state)))
    }
    _ => None,
});
notes!(ZwpInputPopupSurfaceV2, |event| match event {
    zwp_input_popup_surface_v2::Event::TextInputRectangle {
        x,
        y,
        width,
        height,
    } => Some(format!("cursor {x} {y} {width} {height}")),
    _ => None,
});
notes!(ZxdgExportedV2, |event| match event {
    zxdg_exported_v2::Event::Handle { handle } => Some(format!("handle {handle}")),
    _ => None,
});
notes!(ExtForeignToplevelHandleV1, |event| match event {
    ext_foreign_toplevel_handle_v1::Event::Title { title } => Some(format!("title {title}")),
    ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } =>
        Some(format!("id {identifier}")),
    ext_foreign_toplevel_handle_v1::Event::Closed => Some("closed".into()),
    _ => None,
});
notes!(ExtImageCopyCaptureSessionV1, |event| match event {
    ext_image_copy_capture_session_v1::Event::BufferSize { width, height } =>
        Some(format!("size {width} {height}")),
    ext_image_copy_capture_session_v1::Event::Stopped => Some("stopped".into()),
    _ => None,
});
notes!(ExtImageCopyCaptureFrameV1, |event| match event {
    ext_image_copy_capture_frame_v1::Event::Ready => Some("picture".into()),
    ext_image_copy_capture_frame_v1::Event::Failed { reason } =>
        Some(format!("no picture {reason:?}")),
    _ => None,
});
notes!(ZwpTabletToolV2, |event| match event {
    zwp_tablet_tool_v2::Event::ProximityIn { .. } => Some("pen near".into()),
    zwp_tablet_tool_v2::Event::ProximityOut => Some("pen away".into()),
    zwp_tablet_tool_v2::Event::Down { .. } => Some("pen down".into()),
    zwp_tablet_tool_v2::Event::Up => Some("pen up".into()),
    zwp_tablet_tool_v2::Event::Motion { x, y } => Some(format!("pen at {x} {y}")),
    zwp_tablet_tool_v2::Event::Pressure { pressure } => Some(format!("pressure {pressure}")),
    _ => None,
});

/// The windows that a list has announced, in this order.
type Handles = Arc<Mutex<Vec<ExtForeignToplevelHandleV1>>>;

impl Dispatch<ExtForeignToplevelListV1, Handles> for Notes {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        handles: &Handles,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            handles.lock().unwrap().push(toplevel);
        }
    }
    event_created_child!(Notes, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwpTabletSeatV2, ()> for Notes {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Notes, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

delegate_noop!(Notes: XdgActivationV1);
delegate_noop!(Notes: ExtIdleNotifierV1);
delegate_noop!(Notes: ZwpIdleInhibitManagerV1);
delegate_noop!(Notes: ZwpIdleInhibitorV1);
delegate_noop!(Notes: ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Notes: ZwpPointerConstraintsV1);
delegate_noop!(Notes: ZwpPointerGesturesV1);
delegate_noop!(Notes: ZwpRelativePointerManagerV1);
delegate_noop!(Notes: ZwpTextInputManagerV3);
delegate_noop!(Notes: ZwpInputMethodManagerV2);
delegate_noop!(Notes: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Notes: ZwpVirtualKeyboardV1);
delegate_noop!(Notes: ZxdgExporterV2);
delegate_noop!(Notes: ZxdgImporterV2);
delegate_noop!(Notes: ignore ZxdgImportedV2);
delegate_noop!(Notes: XdgSystemBellV1);
delegate_noop!(Notes: ignore XdgToplevelIconManagerV1);
delegate_noop!(Notes: XdgToplevelIconV1);
delegate_noop!(Notes: WpSecurityContextManagerV1);
delegate_noop!(Notes: WpSecurityContextV1);
delegate_noop!(Notes: ZwpTabletManagerV2);
delegate_noop!(Notes: ignore ZwpTabletV2);
delegate_noop!(Notes: ignore ZwpTabletPadV2);
delegate_noop!(Notes: ExtImageCaptureSourceV1);
delegate_noop!(Notes: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Notes: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Notes: ExtImageCopyCaptureManagerV1);

fn heard(app: &App, words: &str) -> bool {
    app.saw(&Seen::Other(words.into()))
}

fn waits_for(app: &mut App, words: &str) {
    app.until(words, |app| heard(app, words));
}

/// What follows the first thing that begins with this.
fn after(app: &App, start: &str) -> Option<String> {
    app.last(|seen| match seen {
        Seen::Other(words) => words.strip_prefix(start).map(str::to_owned),
        _ => None,
    })
}

/// A part of the desktop, which sees the private protocols.
fn part(session: &Session) -> App {
    App::connect(&session.shell_socket())
}

fn is_active(session: &Session, title: &str) -> bool {
    let id = session.window(title);
    session.call(move |state| state.windows.wm.active() == Some(id))
}

fn is_marked(session: &Session, title: &str) -> bool {
    let id = session.window(title);
    session.call(move |state| state.windows.wm.info(id).expect("the window").attention)
}

#[test]
fn private_protocols_are_for_parts_of_the_desktop() {
    let session = Session::start("400x300");
    let app = session.app();
    let part = part(&session);
    for private in [
        "zwp_input_method_manager_v2",
        "zwp_virtual_keyboard_manager_v1",
        "ext_foreign_toplevel_list_v1",
        "ext_output_image_capture_source_manager_v1",
        "ext_foreign_toplevel_image_capture_source_manager_v1",
        "ext_image_copy_capture_manager_v1",
    ] {
        assert!(!app.has_global(private), "every app sees {private}");
        assert!(part.has_global(private), "{private} is missing");
    }
    for public in [
        "xdg_activation_v1",
        "zxdg_exporter_v2",
        "zxdg_importer_v2",
        "ext_idle_notifier_v1",
        "zwp_idle_inhibit_manager_v1",
        "zwp_text_input_manager_v3",
        "zwp_pointer_constraints_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_pointer_gestures_v1",
        "zwp_tablet_manager_v2",
        "wp_content_type_manager_v1",
        "xdg_toplevel_icon_manager_v1",
        "xdg_wm_dialog_v1",
        "xdg_system_bell_v1",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "wp_cursor_shape_manager_v1",
        "wp_security_context_manager_v1",
    ] {
        assert!(app.has_global(public), "{public} is missing");
    }
    // There is no graphics card in memory.
    assert!(!app.has_global("zwp_linux_dmabuf_v1"));
    assert!(!app.has_global("wp_linux_drm_syncobj_manager_v1"));
}

fn token(app: &mut App, serial: Option<u32>) -> String {
    let activation: XdgActivationV1 = app.bind();
    let token = activation.get_activation_token(app.handle(), ());
    if let Some(serial) = serial {
        token.set_serial(serial, app.seat());
    }
    token.commit();
    app.take();
    app.until("the token", |app| after(app, "token ").is_some());
    after(app, "token ").unwrap()
}

#[test]
fn a_window_comes_to_the_front_only_with_a_token_from_somebody_in_use() {
    let session = Session::start("800x600");
    let mut link = session.app();
    let mut browser = session.app();
    browser.window("Browser", (200, 200), BLUE);
    link.window("Chat", (200, 200), RED);
    link.until("the chat has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Chat".into()))
    });
    session.tap(keys::A);
    link.until("the key arrives", |app| app.notes.key != 0);

    // Somebody in the background asks for itself.
    let activation: XdgActivationV1 = browser.bind();
    let own = token(&mut browser, None);
    activation.activate(own, browser.surface("Browser"));
    browser.roundtrip();
    assert!(is_active(&session, "Chat"));
    assert!(is_marked(&session, "Browser"));

    // It can guess numbers as well.
    let guessed = token(&mut browser, Some(link.notes.key));
    activation.activate(guessed, browser.surface("Browser"));
    browser.roundtrip();
    assert!(is_active(&session, "Chat"));

    let key = link.notes.key;
    let handed_over = token(&mut link, Some(key));
    activation.activate(handed_over.clone(), browser.surface("Browser"));
    browser.roundtrip();
    assert!(is_active(&session, "Browser"));
    assert!(!is_marked(&session, "Browser"));

    // Every token raises a window once.
    let chat = session.window("Chat");
    session.call(move |state| state.activate_window(chat));
    activation.activate(handed_over, browser.surface("Browser"));
    activation.activate("nonsense".into(), browser.surface("Browser"));
    browser.roundtrip();
    assert!(is_active(&session, "Chat"));

    // What the session manager gives to an app that it starts.
    let given = session.call(|state| state.activation_token(Some("browser")));
    activation.activate(given, browser.surface("Browser"));
    browser.roundtrip();
    assert!(is_active(&session, "Browser"));
}

#[test]
fn the_taskbars_token_brings_a_minimized_app_back_to_the_front() {
    let session = Session::start("800x600");
    let mut bar = Part::connect(&session.shell_socket());
    bar.layer(
        "taskbar",
        Spot::new(Layer::Top, (100, 50))
            .at(Anchor::Bottom | Anchor::Right)
            .with_keys(),
        GREEN,
    );
    let mut chat = session.app();
    let mut editor = session.app();
    chat.window("Chat", (200, 200), BLUE);
    let id = session.window("Chat");
    editor.window("Editor", (200, 200), RED);
    let activation: XdgActivationV1 = chat.bind();
    for with_serial in [true, false] {
        session.call(move |state| state.minimize_window(id));
        bar.roundtrip();
        bar.take();
        session.click(750.0, 590.0);
        bar.until("the click reaches the tray", |app| {
            app.saw(&Seen::Button(LEFT, false))
        });
        assert!(bar.saw(&Seen::KeyboardEnter("taskbar".into())));

        // The app's own request can light its button, but must not take the keyboard.
        activation.activate(token(&mut chat, None), chat.surface("Chat"));
        chat.roundtrip();
        assert!(is_active(&session, "Editor"));
        assert!(is_marked(&session, "Chat"));
        assert!(session.call(move |state| state.windows.wm.info(id).unwrap().minimized));
        bar.roundtrip();
        assert!(!bar.saw(&Seen::KeyboardLeave("taskbar".into())));

        // The taskbar can pass on the click even without a serial.
        let serial = with_serial.then_some(bar.notes.press);
        chat.take();
        activation.activate(token(&mut bar, serial), chat.surface("Chat"));
        chat.roundtrip();
        assert!(is_active(&session, "Chat"));
        assert!(!is_marked(&session, "Chat"));
        assert!(!session.call(move |state| state.windows.wm.info(id).unwrap().minimized));
        session.tap(keys::A);
        chat.roundtrip();
        assert!(chat.saw(&Seen::KeyboardEnter("Chat".into())));
        assert!(chat.saw(&Seen::Key(keys::A, true)));
    }
}

#[test]
fn a_dialog_belongs_to_the_window_of_another_program() {
    let session = Session::start("800x600");
    let (mut app, mut portal) = (session.app(), part(&session));
    app.window("Editor", (300, 200), BLUE);
    let exporter: ZxdgExporterV2 = app.bind();
    exporter.export_toplevel(app.surface("Editor"), app.handle(), ());
    app.until("the handle", |app| after(app, "handle ").is_some());
    let handle = after(&app, "handle ").unwrap();

    portal.window("Open", (100, 100), RED);
    let importer: ZxdgImporterV2 = portal.bind();
    let imported = importer.import_toplevel(handle, portal.handle(), ());
    imported.set_parent_of(portal.surface("Open"));
    portal.roundtrip();
    let (editor, dialog) = (session.window("Editor"), session.window("Open"));
    let parent = session.call(move |state| state.windows.wm.info(dialog).unwrap().parent);
    assert_eq!(parent, Some(editor));
}

#[test]
fn nobody_there_is_noticed_and_a_video_keeps_the_computer_awake() {
    let session = Session::start("400x300");
    let mut watcher = part(&session);
    let mut player = session.app();
    player.window("Video", (100, 100), RED);
    let inhibit: ZwpIdleInhibitManagerV1 = player.bind();
    let inhibitor = inhibit.create_inhibitor(player.surface("Video"), player.handle(), ());
    player.roundtrip();

    let notifier: ExtIdleNotifierV1 = watcher.bind();
    notifier.get_idle_notification(20, watcher.seat(), watcher.handle(), ());
    assert!(watcher.hears_nothing_for(Duration::from_millis(200)));
    assert!(session.call(|state| state.is_kept_awake()));

    // A window that can't be seen keeps nothing awake.
    let video = session.window("Video");
    session.call(move |state| state.minimize_window(video));
    waits_for(&mut watcher, "idle");
    session.input(motion(5.0, 5.0));
    waits_for(&mut watcher, "back");

    session.call(move |state| state.activate_window(video));
    watcher.take();
    assert!(watcher.hears_nothing_for(Duration::from_millis(200)));
    inhibitor.destroy();
    player.roundtrip();
    waits_for(&mut watcher, "idle");

    // The lock screen has to come even if the video goes on.
    session.input(motion(9.0, 9.0));
    watcher.until("somebody is back", |app| {
        app.count(|seen| *seen == Seen::Other("back".into())) > 0
    });
    let _again = inhibit.create_inhibitor(player.surface("Video"), player.handle(), ());
    player.roundtrip();
    session.call(|state| state.cover());
    watcher.take();
    waits_for(&mut watcher, "idle");
}

struct Writer {
    app: App,
    method: ZwpInputMethodV2,
}

fn input_method(session: &Session) -> Writer {
    let mut app = part(session);
    let manager: ZwpInputMethodManagerV2 = app.bind();
    let method = manager.get_input_method(app.seat(), app.handle(), ());
    app.roundtrip();
    Writer { app, method }
}

/// An app whose text cursor is at 20, 30 in its window.
fn writes(app: &mut App) -> ZwpTextInputV3 {
    let manager: ZwpTextInputManagerV3 = app.bind();
    let input = manager.get_text_input(app.seat(), app.handle(), ());
    waits_for(app, "text enters");
    input.enable();
    input.set_surrounding_text("Tokyo".into(), 5, 5);
    input.set_cursor_rectangle(20, 30, 2, 16);
    input.commit();
    app.roundtrip();
    input
}

#[test]
fn an_input_method_writes_into_an_app() {
    let session = Session::start("400x300");
    let mut writer = input_method(&session);
    let mut app = session.app();
    app.window("Letter", (200, 150), WHITE);
    session.put("Letter", 50, 40);
    writes(&mut app);
    waits_for(&mut writer.app, "write");
    assert!(heard(&writer.app, "around Tokyo"));

    // The list of words lies below the cursor.
    let list = writer.app.bare_surface("words");
    writer
        .method
        .get_input_popup_surface(&list, writer.app.handle(), ());
    let words = writer.app.buffer((60, 40), RED);
    list.attach(Some(&words), 0, 0);
    list.damage_buffer(0, 0, 60, 40);
    list.commit();
    writer.app.roundtrip();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(70, 40 + 30 + 16), Some(RED));
    assert_eq!(
        picture.pixel(70, 40 + 30 + 15),
        Some(WHITE),
        "the line can be read"
    );

    // And above it, where there is no room.
    session.put("Letter", 50, 220);
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(70, 249), Some(RED));
    assert_eq!(picture.pixel(70, 250), Some(WHITE));

    let serial = writer.app.count(|seen| *seen == Seen::Other("done".into()));
    writer.method.set_preedit_string("とう".into(), 0, 6);
    writer.method.commit(serial as u32);
    writer.method.commit_string("東京".into());
    writer.method.commit(serial as u32);
    writer.app.roundtrip();
    waits_for(&mut app, "text 東京");
    assert!(heard(&app, "draft とう"));

    // Another program can't be the input method at the same time.
    let mut second = input_method(&session);
    waits_for(&mut second.app, "taken");
}

#[test]
fn keys_go_through_the_input_method_and_back() {
    let session = Session::start("400x300");
    let mut writer = input_method(&session);
    let mut app = session.app();
    app.window("Letter", (200, 150), WHITE);
    writes(&mut app);
    waits_for(&mut writer.app, "write");
    let grab = writer.method.grab_keyboard(writer.app.handle(), ());
    writer.app.roundtrip();
    app.take();
    session.tap(keys::A);
    waits_for(&mut writer.app, &format!("key {} 0", keys::A));
    app.roundtrip();
    assert_eq!(app.count(|seen| matches!(seen, Seen::Key(..))), 0);

    // It has no use for the key, so it hands it on.
    let keyboards: ZwpVirtualKeyboardManagerV1 = writer.app.bind();
    let keyboard = keyboards.create_virtual_keyboard(writer.app.seat(), writer.app.handle(), ());
    let nothing = std::fs::File::open("/dev/null").unwrap();
    keyboard.keymap(0, nothing.as_fd(), 0);
    keyboard.key(1, keys::A, 1);
    keyboard.key(2, keys::A, 0);
    writer.app.roundtrip();
    app.until("the key comes back", |app| {
        app.saw(&Seen::Key(keys::A, false))
    });
    let grabbed = |app: &App| app.count(|seen| *seen == Seen::Other(format!("key {} 1", keys::A)));
    assert_eq!(grabbed(&writer.app), 1, "it mustn't come around again");

    // Another program with a virtual keyboard writes nothing.
    let mut stranger = part(&session);
    let keyboards: ZwpVirtualKeyboardManagerV1 = stranger.bind();
    let fake = keyboards.create_virtual_keyboard(stranger.seat(), stranger.handle(), ());
    fake.keymap(0, nothing.as_fd(), 0);
    fake.key(1, keys::B, 1);
    stranger.roundtrip();
    app.roundtrip();
    assert!(!app.saw(&Seen::Key(keys::B, true)));

    // Passwords for the lock screen are none of its business.
    session.call(|state| state.cover());
    writer.app.roundtrip();
    writer.app.take();
    session.tap(keys::B);
    writer.app.roundtrip();
    assert_eq!(after(&writer.app, "key "), None);
    drop(grab);
}

fn move_by(x: f64, y: f64) -> Input {
    Input::Motion {
        delta: (x, y).into(),
        unaccelerated: (x / 2.0, y / 2.0).into(),
        time: time(),
    }
}

fn pointer_at(session: &Session) -> (f64, f64) {
    let at = session.call(|state| state.seat.pointer_location());
    (at.x, at.y)
}

#[test]
fn a_game_holds_the_pointer_while_it_is_used() {
    let session = Session::start("400x300");
    let mut game = session.app();
    game.window("Game", (200, 200), BLUE);
    session.put("Game", 0, 0);
    session.click(100.0, 100.0);
    let relative: ZwpRelativePointerManagerV1 = game.bind();
    relative.get_relative_pointer(game.pointer(), game.handle(), ());
    let constraints: ZwpPointerConstraintsV1 = game.bind();
    let lock = constraints.lock_pointer(
        game.surface("Game"),
        game.pointer(),
        None,
        Lifetime::Persistent,
        game.handle(),
        (),
    );
    waits_for(&mut game, "held");
    session.input(move_by(30.0, -4.0));
    waits_for(&mut game, "by 30 -4 (15)");
    assert_eq!(pointer_at(&session), (100.0, 100.0));

    // Another window gets the keyboard, and the pointer is free.
    let mut other = session.app();
    other.window("Other", (50, 50), RED);
    waits_for(&mut game, "free");
    session.input(move_by(30.0, 0.0));
    assert_eq!(pointer_at(&session), (130.0, 100.0));

    // Coming back holds it again.
    session.put("Other", 300, 200);
    game.take();
    session.click(120.0, 100.0);
    waits_for(&mut game, "held");
    lock.set_cursor_position_hint(10.0, 20.0);
    game.surface("Game").commit();
    lock.destroy();
    game.roundtrip();
    assert_eq!(
        pointer_at(&session),
        (10.0, 20.0),
        "where the game drew its own"
    );
}

/// A game that holds the pointer could otherwise keep it from the question, or put it where the button is.
#[test]
fn a_question_what_an_app_may_do_sets_the_pointer_free() {
    let session = Session::start("800x600");
    let mut game = session.app();
    game.window("Game", (800, 560), BLUE);
    session.put("Game", 0, 30);
    session.click(20.0, 100.0);
    let relative: ZwpRelativePointerManagerV1 = game.bind();
    relative.get_relative_pointer(game.pointer(), game.handle(), ());
    let constraints: ZwpPointerConstraintsV1 = game.bind();
    let lock = constraints.lock_pointer(
        game.surface("Game"),
        game.pointer(),
        None,
        Lifetime::Persistent,
        game.handle(),
        (),
    );
    waits_for(&mut game, "held");
    let mut doma = Part::connect(&session.shell_socket());
    let ask = Spot::new(Layer::Overlay, (300, 200)).with_all_keys();
    doma.layer("ask", ask, WHITE);
    game.roundtrip();
    game.take();
    session.input(move_by(30.0, 0.0));
    assert_eq!(pointer_at(&session), (50.0, 100.0));
    lock.set_cursor_position_hint(400.0, 270.0);
    game.surface("Game").commit();
    lock.destroy();
    game.roundtrip();
    assert_eq!(pointer_at(&session), (50.0, 100.0), "the app moves nothing");
    let sees = game.count(|seen| matches!(seen, Seen::Other(words) if words.starts_with("by ")));
    assert_eq!(sees, 0, "and doesn't see where it goes");
}

#[test]
fn a_pointer_that_is_confined_slides_along_the_edge() {
    let session = Session::start("400x300");
    let mut app = session.app();
    app.window("Map", (200, 200), BLUE);
    session.put("Map", 100, 50);
    session.click(150.0, 100.0);
    let constraints: ZwpPointerConstraintsV1 = app.bind();
    let _confined = constraints.confine_pointer(
        app.surface("Map"),
        app.pointer(),
        None,
        Lifetime::Persistent,
        app.handle(),
        (),
    );
    waits_for(&mut app, "held");
    session.input(move_by(-500.0, 10.0));
    assert_eq!(pointer_at(&session), (100.0, 110.0));
    session.input(move_by(20.0, 500.0));
    let (x, y) = pointer_at(&session);
    assert!(x == 120.0 && (249.0..250.0).contains(&y), "{x} {y}");
}

#[test]
fn gestures_reach_the_window_under_the_pointer() {
    use doma_compositor::seat::Gesture;
    let session = Session::start("400x300");
    let mut app = session.app();
    app.window("Map", (200, 200), BLUE);
    session.put("Map", 0, 0);
    session.input(motion(50.0, 50.0));
    let gestures: ZwpPointerGesturesV1 = app.bind();
    gestures.get_pinch_gesture(app.pointer(), app.handle(), ());
    app.roundtrip();
    let time = time();
    session.inputs([
        Input::Gesture(Gesture::PinchBegin { fingers: 2, time }),
        Input::Gesture(Gesture::PinchUpdate {
            delta: (0.0, 0.0).into(),
            scale: 1.5,
            rotation: 0.0,
            time,
        }),
        Input::Gesture(Gesture::PinchEnd {
            cancelled: false,
            time,
        }),
    ]);
    waits_for(&mut app, "pinch over 0");
    assert!(heard(&app, "pinch with 2") && heard(&app, "pinch to 1.5"));
}

#[test]
fn a_preview_gets_every_key_until_somebody_wants_out() {
    let session = Session::start("400x300");
    session.call(|state| {
        let keys = [
            ("files", "Super+B"),
            ("tasks", "Ctrl+Shift+Escape"),
            ("box", "Ctrl+Alt+Delete"),
        ];
        let keys = keys.map(|(id, keys)| (id.to_owned(), keys.to_owned()));
        let problems = state.seat.shortcuts.set(keys.to_vec());
        assert!(problems.is_empty());
    });
    let mut app = session.app();
    app.window("Preview", (200, 200), BLUE);
    let manager: ZwpKeyboardShortcutsInhibitManagerV1 = app.bind();
    manager.inhibit_shortcuts(app.surface("Preview"), app.seat(), app.handle(), ());
    waits_for(&mut app, "every key");
    let shortcut = || {
        session.inputs([
            key_down(keys::SUPER),
            key_down(keys::B),
            key_up(keys::B),
            key_up(keys::SUPER),
        ]);
    };
    shortcut();
    app.until("the keys arrive", |app| app.saw(&Seen::Key(keys::B, false)));
    // The one that opens Task Manager works all the same, because the app may be stuck.
    session.inputs([
        key_down(keys::CTRL),
        key_down(keys::SHIFT),
        key_down(keys::ESC),
        key_up(keys::ESC),
        key_up(keys::SHIFT),
        key_up(keys::CTRL),
    ]);
    session.until("Task Manager is wanted", |notice| {
        *notice == Notice::Shortcut("tasks".into())
    });
    session.inputs([
        key_down(keys::CTRL),
        key_down(keys::ALT),
        key_down(keys::DELETE),
        key_up(keys::DELETE),
        key_up(keys::ALT),
        key_up(keys::CTRL),
    ]);
    session.until("the box is wanted", |notice| {
        *notice == Notice::Shortcut("box".into())
    });

    session.inputs([
        key_down(keys::SUPER),
        key_down(keys::ESC),
        key_up(keys::ESC),
        key_up(keys::SUPER),
    ]);
    waits_for(&mut app, "no shortcuts");
    app.take();
    shortcut();
    session.until("the shortcut works again", |notice| {
        *notice == Notice::Shortcut("files".into())
    });
    app.roundtrip();
    assert!(!app.saw(&Seen::Key(keys::B, true)));

    // Whoever comes back wants it as before.
    session.app().window("Other", (50, 50), RED);
    let preview = session.window("Preview");
    session.call(move |state| state.activate_window(preview));
    waits_for(&mut app, "every key");
}

#[test]
fn a_window_can_have_an_icon_of_its_own_and_ring_the_bell() {
    let session = Session::start("400x300");
    let mut app = session.app();
    app.window("Chat", (100, 100), BLUE);
    let id = session.window("Chat");
    assert_eq!(session.call(move |state| state.window_icon(id)), None);
    let icons: XdgToplevelIconManagerV1 = app.bind();
    let icon = icons.create_icon(app.handle(), ());
    icon.set_name("face-smile".into());
    let picture = app.buffer((16, 16), RED);
    icon.add_buffer(&picture, 1);
    icons.set_icon(app.toplevel("Chat"), Some(&icon));
    app.surface("Chat").commit();
    app.roundtrip();
    let icon = session
        .call(move |state| state.window_icon(id))
        .expect("an icon");
    assert_eq!(icon.name.as_deref(), Some("face-smile"));
    let shown = session.call(move |state| state.windows.icon_name(id));
    assert_eq!(shown.as_deref(), Some("face-smile"), "in the title");
    assert_eq!(icon.pictures.len(), 1);
    assert_eq!(icon.pictures[0].0.pixel(8, 8), Some(RED));

    let mut other = session.app();
    other.window("Other", (50, 50), RED);
    let bell: XdgSystemBellV1 = app.bind();
    bell.ring(Some(app.surface("Chat")));
    app.flush();
    session.until("the bell rings", |notice| {
        *notice == Notice::Bell { window: Some(id) }
    });
    assert!(is_marked(&session, "Chat"));
}

#[test]
fn an_app_in_a_sandbox_is_an_ordinary_app() {
    let session = Session::start("400x300");
    let mut launcher = session.app();
    let path = session.folder().join("sandbox");
    let listener = UnixListener::bind(&path).unwrap();
    let (stays_open, closes) = rustix::pipe::pipe().unwrap();
    let manager: WpSecurityContextManagerV1 = launcher.bind();
    let context =
        manager.create_listener(listener.as_fd(), stays_open.as_fd(), launcher.handle(), ());
    context.set_app_id("org.example.Chat".into());
    context.commit();
    launcher.roundtrip();

    let mut app = App::connect(&path);
    assert!(!app.has_global("wp_security_context_manager_v1"));
    assert!(!app.has_global("ext_image_copy_capture_manager_v1"));
    app.window("Chat", (100, 100), RED);
    session.window("Chat");
    drop(closes);
}

fn tablet() -> TabletDescriptor {
    TabletDescriptor {
        name: "Tablet".into(),
        usb_id: None,
        syspath: None,
    }
}

fn pen() -> TabletToolDescriptor {
    TabletToolDescriptor {
        tool_type: TabletToolType::Pen,
        hardware_serial: 7,
        hardware_id_wacom: 0,
        capabilities: TabletToolCapabilities::PRESSURE,
    }
}

#[test]
fn a_pen_draws_in_apps_that_know_pens_and_points_elsewhere() {
    let session = Session::start("400x300");
    let mut paint = session.app();
    let mut text = session.app();
    let manager: ZwpTabletManagerV2 = paint.bind();
    manager.get_tablet_seat(paint.seat(), paint.handle(), ());
    paint.window("Paint", (100, 100), WHITE);
    text.window("Text", (100, 100), BLUE);
    session.put("Paint", 0, 0);
    session.put("Text", 200, 0);
    let axes = |pressure| AxisFrame {
        pressure: Some(pressure),
        ..AxisFrame::default()
    };
    let pen_moves = |x: f64, y: f64, pressure| {
        Input::Pen(Pen::Move {
            tool: pen(),
            at: (x, y).into(),
            axes: axes(pressure),
            time: time(),
        })
    };
    let tip = |down| {
        Input::Pen(Pen::Tip {
            tool: pen(),
            down,
            time: time(),
        })
    };
    session.inputs([
        Input::Pen(Pen::Plugged(tablet())),
        Input::Pen(Pen::Near {
            tablet: tablet(),
            tool: pen(),
            at: (50.0, 50.0).into(),
            axes: AxisFrame::default(),
            time: time(),
        }),
        tip(true),
        pen_moves(60.0, 70.0, 0.5),
        tip(false),
    ]);
    waits_for(&mut paint, "pen up");
    assert!(heard(&paint, "pen near") && heard(&paint, "pen down"));
    assert!(heard(&paint, "pen at 60 70") && heard(&paint, "pressure 32767"));
    assert_eq!(paint.count(|seen| matches!(seen, Seen::Button(..))), 0);
    assert!(is_active(&session, "Paint"));

    session.inputs([pen_moves(250.0, 20.0, 0.0), tip(true), tip(false)]);
    text.until("it is a click there", |app| {
        app.saw(&Seen::Button(LEFT, false))
    });
    assert!(is_active(&session, "Text"));
    session.input(Input::Pen(Pen::Away {
        tool: pen(),
        time: time(),
    }));
}

/// Somebody who shares a screen, such as the portal.
struct Viewer {
    app: App,
    session: ExtImageCopyCaptureSessionV1,
    size: (i32, i32),
}

impl Viewer {
    fn new(mut app: App, source: &ExtImageCaptureSourceV1, options: Copying) -> Viewer {
        let copies: ExtImageCopyCaptureManagerV1 = app.bind();
        app.take();
        let session = copies.create_session(source, options, app.handle(), ());
        let mut viewer = Viewer {
            app,
            session,
            size: (0, 0),
        };
        viewer.learn_size();
        viewer
    }

    fn of_display(session: &Session, options: Copying) -> Viewer {
        let app = part(session);
        let sources: ExtOutputImageCaptureSourceManagerV1 = app.bind();
        let source = sources.create_source(app.output(0), app.handle(), ());
        Viewer::new(app, &source, options)
    }

    fn learn_size(&mut self) {
        self.app
            .until("the size", |app| after(app, "size ").is_some());
        let size = after(&self.app, "size ").unwrap();
        let (width, height) = size.split_once(' ').unwrap();
        self.size = (width.parse().unwrap(), height.parse().unwrap());
    }

    /// Asks for the next picture. It arrives when there is one.
    fn ask(&mut self) -> (ExtImageCopyCaptureFrameV1, OwnedFd) {
        let (width, height) = self.size;
        let shm: wl_shm::WlShm = self.app.bind();
        let memory =
            rustix::fs::memfd_create("shared", rustix::fs::MemfdFlags::CLOEXEC).expect("memory");
        rustix::fs::ftruncate(&memory, (width * height * 4) as u64).unwrap();
        let pool = shm.create_pool(memory.as_fd(), width * height * 4, self.app.handle(), ());
        let buffer: wl_buffer::WlBuffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Abgr8888,
            self.app.handle(),
            (),
        );
        let frame = self.session.create_frame(self.app.handle(), ());
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width, height);
        frame.capture();
        self.app.roundtrip();
        (frame, memory)
    }

    fn receive(&mut self, (frame, memory): (ExtImageCopyCaptureFrameV1, OwnedFd)) -> Picture {
        waits_for(&mut self.app, "picture");
        self.app.take();
        frame.destroy();
        let mut pixels = Vec::new();
        std::fs::File::from(memory)
            .read_to_end(&mut pixels)
            .unwrap();
        Picture {
            width: self.size.0 as u32,
            height: self.size.1 as u32,
            pixels,
        }
    }

    fn picture(&mut self) -> Picture {
        let asked = self.ask();
        self.receive(asked)
    }

    fn waits(&mut self) -> bool {
        self.app.roundtrip();
        !heard(&self.app, "picture")
    }
}

#[test]
fn a_shared_display_is_what_is_on_it_and_comes_only_when_something_changes() {
    let session = Session::with(&["300x200*1.5"], |_| {});
    let mut app = session.app();
    app.window("One", (100, 60), RED);
    session.put("One", 10, 10);
    session.rest();
    let mut viewer = Viewer::of_display(&session, Copying::empty());
    assert_eq!(viewer.size, (300, 200));
    assert!(viewer.picture() == session.picture("HEADLESS-1"));

    let asked = viewer.ask();
    assert!(viewer.waits(), "nothing is new");
    app.paint("One", GREEN);
    let picture = viewer.receive(asked);
    assert_eq!(picture.pixel(30, 30), Some(GREEN));
}

#[test]
fn the_pointer_is_shared_only_if_it_was_asked_for() {
    let session = Session::start("300x200");
    session.input(motion(100.0, 100.0));
    session.rest();
    let without = Viewer::of_display(&session, Copying::empty()).picture();
    let with = Viewer::of_display(&session, Copying::PaintCursors).picture();
    assert!(without == session.picture("HEADLESS-1"));
    assert!(with != without);
    assert!(with == session.panel("HEADLESS-1"));
}

/// Whoever sends keys could say yes to itself, also if it is the input method.
#[test]
fn keys_of_a_program_never_answer_a_question() {
    let session = Session::start("800x600");
    let mut writer = input_method(&session);
    let mut app = session.app();
    app.window("Letter", (200, 150), WHITE);
    writes(&mut app);
    waits_for(&mut writer.app, "write");
    let _grab = writer.method.grab_keyboard(writer.app.handle(), ());
    let keyboards: ZwpVirtualKeyboardManagerV1 = writer.app.bind();
    let keyboard = keyboards.create_virtual_keyboard(writer.app.seat(), writer.app.handle(), ());
    let nothing = std::fs::File::open("/dev/null").unwrap();
    keyboard.keymap(0, nothing.as_fd(), 0);
    writer.app.roundtrip();

    let mut doma = Part::connect(&session.shell_socket());
    let spot = Spot::new(Layer::Overlay, (300, 200)).with_all_keys();
    doma.layer("ask", spot, WHITE);
    doma.until("the question has the keyboard", |doma| {
        doma.saw(&Seen::KeyboardEnter("ask".into()))
    });
    doma.take();
    keyboard.key(1, keys::B, 1);
    keyboard.key(2, keys::B, 0);
    writer.app.roundtrip();
    // The real keyboard writes there, and not through the input method, which listened a moment ago.
    writer.app.take();
    session.tap(keys::A);
    doma.until("a real key arrives", |doma| {
        doma.saw(&Seen::Key(keys::A, true))
    });
    assert!(!doma.saw(&Seen::Key(keys::B, true)));
    writer.app.roundtrip();
    assert_eq!(after(&writer.app, "key "), None);
}

#[test]
fn a_question_for_the_owner_is_never_shared() {
    let session = Session::start("300x200");
    let mut app = session.app();
    app.window("One", (100, 60), RED);
    session.put("One", 0, 0);
    let mut viewer = Viewer::of_display(&session, Copying::empty());
    viewer.picture();

    let mut doma = part(&session);
    doma.window("confirm", (80, 80), WHITE);
    app.paint("One", GREEN);
    let asked = viewer.ask();
    session.rest();
    assert!(viewer.waits());
    let _: ExtForeignToplevelListV1 = doma.bind_with(Handles::default());
    doma.roundtrip();
    assert!(heard(&doma, "title One") && !heard(&doma, "title confirm"));
    doma.close("confirm");
    let picture = viewer.receive(asked);
    assert!(picture == session.picture("HEADLESS-1"));
}

#[test]
fn a_shared_window_is_that_window_and_nothing_else() {
    let session = Session::start("400x300");
    let mut app = session.app();
    app.window("One", (100, 60), RED);
    app.window("Two", (100, 60), BLUE);
    session.put("One", 50, 50);
    session.put("Two", 60, 60);

    let mut viewer = part(&session);
    let handles = Handles::default();
    let _: ExtForeignToplevelListV1 = viewer.bind_with(handles.clone());
    viewer.roundtrip();
    let one = session.window("One");
    assert!(heard(&viewer, &format!("id {}", identifier(one))));
    let sources: ExtForeignToplevelImageCaptureSourceManagerV1 = viewer.bind();
    // They come in the order in which they were opened.
    let source = sources.create_source(&handles.lock().unwrap()[0], viewer.handle(), ());
    let mut viewer = Viewer::new(viewer, &source, Copying::empty());
    assert_eq!(viewer.size, (100, 60));
    let red = |picture: Picture| {
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == RED)
    };
    assert!(red(viewer.picture()), "the other window lies over it");

    // What happens elsewhere is none of the viewer's business.
    let asked = viewer.ask();
    app.paint("Two", GREEN);
    session.rest();
    assert!(viewer.waits());
    app.paint("One", WHITE);
    assert_eq!(viewer.receive(asked).pixel(50, 30), Some(WHITE));

    let _asked = viewer.ask();
    app.close("One");
    waits_for(&mut viewer.app, "stopped");
}

#[test]
fn locking_ends_what_is_shared_for_good() {
    let session = Session::start("300x200");
    let mut app = session.app();
    app.window("One", (100, 60), RED);
    let look = || {
        let viewer = part(&session);
        let output: wayland_client::protocol::wl_output::WlOutput = viewer.bind();
        let sources: ExtOutputImageCaptureSourceManagerV1 = viewer.bind();
        let source = sources.create_source(&output, viewer.handle(), ());
        (viewer, source)
    };
    let (viewer, source) = look();
    let mut viewer = Viewer::new(viewer, &source, Copying::empty());
    viewer.picture();
    let _asked = viewer.ask();
    session.call(|state| state.cover());
    waits_for(&mut viewer.app, "stopped");
    session.call(|state| state.uncover());
    // Whoever comes afterwards sees something again.
    let (viewer, source) = look();
    Viewer::new(viewer, &source, Copying::empty()).picture();
}

#[test]
fn closing_programs_leave_nothing_behind() {
    let session = Session::start("300x200");
    for _ in 0..20 {
        let mut viewer = Viewer::of_display(&session, Copying::empty());
        viewer.picture();
        let _asked = viewer.ask();
        let mut writer = input_method(&session);
        let mut app = session.app();
        app.window("Letter", (100, 100), WHITE);
        writes(&mut app);
        waits_for(&mut writer.app, "write");
        let _grab = writer.method.grab_keyboard(writer.app.handle(), ());
        writer.app.roundtrip();
    }
    let mut app = session.app();
    app.window("Still works", (100, 100), WHITE);
    app.until("it has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Still works".into()))
    });
    session.tap(keys::A);
    app.until("keys arrive", |app| app.saw(&Seen::Key(keys::A, true)));
}

/// Programs that are really used. Each test is skipped on a computer that doesn't have the program.
mod real {
    use super::*;
    use std::{
        io::Write,
        net::{TcpListener, TcpStream},
        process::{Child, Command, Stdio},
    };

    const RETURN: u32 = 28;

    fn is_there(program: &str) -> bool {
        let there = Path::new("/usr/bin").join(program).exists();
        if !there {
            eprintln!("Skipped: {program} isn't installed");
        }
        there
    }

    fn with_x11(display: &str) -> (Session, String) {
        let session = Session::with(&[display], |options: &mut Options| {
            options.satellite = Some("/usr/bin/xwayland-satellite".into());
        });
        let x11 = session
            .call(|state| doma_compositor::thirdparty::x11_display(state))
            .expect("a display for X11");
        (session, x11)
    }

    /// Nothing of the owner's session gets into it.
    fn program(session: &Session, name: &str) -> Command {
        let home = session.folder().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let mut command = Command::new(name);
        command
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", session.folder())
            .env("LANG", "C.UTF-8")
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env("NO_AT_BRIDGE", "1")
            .env("GSETTINGS_BACKEND", "memory")
            .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// Ends the program with the test, also if that fails.
    struct Ends(Child);

    impl Drop for Ends {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn opened(session: &Session) -> doma_compositor::wm::WindowId {
        match session.until("a window opens", |notice| {
            matches!(notice, Notice::WindowOpened(_))
        }) {
            Notice::WindowOpened(id) => id,
            _ => unreachable!(),
        }
    }

    #[test]
    fn an_x11_app_shows_up_and_the_server_starts_with_it() {
        if !is_there("xwayland-satellite") || !is_there("glxgears") {
            return;
        }
        let (session, display) = with_x11("640x480");
        let runs = |session: &Session| {
            session.call(|state| doma_compositor::thirdparty::x11_is_running(state))
        };
        assert!(!runs(&session), "nobody has asked for it");
        let _gears = Ends(
            program(&session, "glxgears")
                .env("DISPLAY", &display)
                .spawn()
                .unwrap(),
        );
        let id = opened(&session);
        assert!(runs(&session));
        let title = session.call(move |state| state.windows.info(id).unwrap().title.to_string());
        assert_eq!(title, "glxgears");
        // It is alive: the wheels turn.
        let first = session.picture_of(id);
        let deadline = Instant::now() + PATIENCE;
        while session.picture_of(id) == first {
            assert!(Instant::now() < deadline, "it doesn't move");
            session.quiet(Duration::from_millis(20));
        }
    }

    /// An X11 app and one made with GTK, dragged to a display with another scale and back with the keys.
    #[test]
    fn other_apps_go_to_a_display_with_another_scale_and_back() {
        use doma_compositor::wm::Side;
        if !is_there("xwayland-satellite") || !is_there("glxgears") || !is_there("zenity") {
            return;
        }
        let displays = ["1500x1200*1.5+0+0", "1600x1200+1000+100"];
        for name in ["glxgears", "zenity"] {
            let session = Session::with(&displays, |options: &mut Options| {
                options.satellite = Some("/usr/bin/xwayland-satellite".into());
            });
            let x11 = session
                .call(|state| doma_compositor::thirdparty::x11_display(state))
                .expect("a display for X11");
            let mut command = program(&session, name);
            match name {
                "glxgears" => command.env("DISPLAY", &x11),
                _ => command
                    .args(["--info", "--text=Hello", "--title=zenity"])
                    .env("GDK_BACKEND", "wayland")
                    .env("WAYLAND_DISPLAY", session.socket()),
            };
            let _app = Ends(command.spawn().unwrap());
            let id = opened(&session);
            let place = |session: &Session| {
                let info = session.call(move |state| state.windows.info(id).unwrap());
                let content = info.content;
                (content.x, content.y, content.width, content.height)
            };
            session.quiet(Duration::from_millis(500));
            let before = place(&session);
            let (x, y) = (f64::from(before.0) + 50.0, f64::from(before.1) + 50.0);
            // With Super it can be held anywhere.
            session.inputs([key_down(keys::SUPER), motion(x, y), press(LEFT)]);
            for step in 1..=60 {
                session.input(motion(x + 20.0 * f64::from(step), y));
                session.quiet(Duration::from_millis(10));
                let now = place(&session);
                assert_eq!((now.0, now.1), (before.0 + 20 * step, before.1), "{name}");
            }
            session.inputs([release(LEFT), key_up(keys::SUPER)]);
            session.quiet(Duration::from_millis(500));
            let there = place(&session);
            // An X11 app counts in pixels. It keeps those or its size on the desktop, whichever it hears of first.
            let size = (there.2, there.3);
            let in_pixels = (before.2 * 3 / 2, before.3 * 3 / 2);
            let keeps_pixels = name == "glxgears" && size == in_pixels;
            assert!(
                keeps_pixels || size == (before.2, before.3),
                "{name}: {size:?}"
            );
            session.call(move |state| state.send_window(id, Side::Left));
            session.quiet(Duration::from_millis(500));
            assert!(place(&session).0 < 1000, "{name} is on the first one");
            session.call(move |state| state.send_window(id, Side::Right));
            session.quiet(Duration::from_millis(500));
            assert_eq!(place(&session), there, "{name}");
        }
    }

    #[test]
    fn an_x11_app_takes_half_of_the_display_and_goes_back() {
        if !is_there("xwayland-satellite") || !is_there("glxgears") {
            return;
        }
        let (session, display) = with_x11("800x600");
        let _gears = Ends(
            program(&session, "glxgears")
                .env("DISPLAY", &display)
                .spawn()
                .unwrap(),
        );
        let id = opened(&session);
        let place = |session: &Session| {
            let content = session.call(move |state| state.windows.info(id).unwrap().content);
            (content.x, content.y, content.width, content.height)
        };
        let before = place(&session);
        // It has drawn that when its window has the size.
        let until = |wanted| {
            let deadline = Instant::now() + PATIENCE;
            while place(&session) != wanted {
                assert!(Instant::now() < deadline, "it is at {:?}", place(&session));
                session.quiet(Duration::from_millis(20));
            }
        };
        let right = doma_compositor::wm::Half::Right;
        session.call(move |state| state.halve_window(id, right));
        until((400, 0, 400, 600));
        session.call(move |state| state.restore_window(id));
        until(before);
    }

    /// Everything of a session that stays while the desktop is replaced: the sockets, and the app proxy.
    struct Stays {
        folder: tempfile::TempDir,
        direct: UnixListener,
    }

    impl Stays {
        fn new() -> Stays {
            let folder = tempfile::tempdir().unwrap();
            let doma = folder.path().join("doma");
            std::fs::create_dir(&doma).unwrap();
            let direct = UnixListener::bind(doma.join("wayland-direct")).unwrap();
            direct.set_nonblocking(true).unwrap();
            let apps = UnixListener::bind(folder.path().join("wayland-doma-0")).unwrap();
            apps.set_nonblocking(true).unwrap();
            // It serves apps until the test program ends.
            std::thread::spawn(move || {
                // Nobody takes its place, so there is never anything to read here.
                let (stays, _open) = std::io::pipe().unwrap();
                let direct = doma.join("wayland-direct");
                let proxy = doma_app_proxy::proxy::Proxy::new(apps, direct, stays.into());
                proxy.unwrap().run()
            });
            Stays { folder, direct }
        }

        fn desktop(&self) -> (Session, String) {
            let session = Session::with(&["640x480"], |options: &mut Options| {
                options.satellite = Some("/usr/bin/xwayland-satellite".into());
                options.wayland = Listen::Given(self.direct.try_clone().unwrap().into());
                options.app_proxy = i32::try_from(std::process::id()).ok();
            });
            let x11 = session.call(|state| doma_compositor::thirdparty::x11_display(state));
            (session, x11.expect("a display for X11"))
        }

        fn note(&self) -> PathBuf {
            self.folder.path().join("doma/x11.json")
        }
    }

    impl Drop for Stays {
        fn drop(&mut self) {
            // The X server outlives the last desktop, and here nobody ends the session.
            let note = std::fs::read(self.note()).unwrap_or_default();
            let note = serde_json::from_slice::<serde_json::Value>(&note).unwrap_or_default();
            let pid = note["pid"].as_i64().and_then(|pid| i32::try_from(pid).ok());
            if let Some(pid) = pid.and_then(rustix::process::Pid::from_raw) {
                // Together with the real X server, which would otherwise remove the files a moment later, when they may belong
                // to another desktop already.
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                let number = &note["display"];
                let _ = std::fs::remove_file(format!("/tmp/.X{number}-lock"));
                let _ = std::fs::remove_file(format!("/tmp/.X11-unix/X{number}"));
            }
        }
    }

    #[test]
    fn x11_apps_stay_open_when_the_desktop_is_replaced() {
        if !is_there("xwayland-satellite") || !is_there("glxgears") {
            return;
        }
        let stays = Stays::new();
        let (session, display) = stays.desktop();
        let mut gears = Ends(
            program(&session, "glxgears")
                .env("DISPLAY", &display)
                .spawn()
                .unwrap(),
        );
        opened(&session);
        drop(session);

        let (session, again) = stays.desktop();
        assert_eq!(again, display, "open apps look for their server there");
        let runs = |session: &Session| {
            session.call(|state| doma_compositor::thirdparty::x11_is_running(state))
        };
        assert!(runs(&session), "it is the one from before");
        let id = opened(&session);
        let title = session.call(move |state| state.windows.info(id).unwrap().title.to_string());
        assert_eq!(title, "glxgears");
        assert!(gears.0.try_wait().unwrap().is_none());

        // Its end is noticed, and the next app gets a new one.
        let note = std::fs::read(stays.note()).unwrap();
        let note: serde_json::Value = serde_json::from_slice(&note).unwrap();
        let pid = rustix::process::Pid::from_raw(note["pid"].as_i64().unwrap() as i32).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
        session.until("its window closes", |notice| {
            *notice == Notice::WindowClosed(id)
        });
        let deadline = Instant::now() + PATIENCE;
        while runs(&session) {
            assert!(Instant::now() < deadline, "nobody noticed");
            session.quiet(Duration::from_millis(5));
        }
        assert!(!stays.note().exists());
        let _gears = Ends(
            program(&session, "glxgears")
                .env("DISPLAY", &display)
                .spawn()
                .unwrap(),
        );
        opened(&session);
        assert!(runs(&session) && stays.note().exists());
    }

    #[test]
    fn the_app_proxy_says_who_is_behind_a_window() {
        if !is_there("wl-copy") || !is_there("wl-paste") || !is_there("zenity") {
            return;
        }
        let stays = Stays::new();
        let app = |session: &Session, name: &str| {
            let mut app = program(session, name);
            app.env(
                "WAYLAND_DISPLAY",
                stays.folder.path().join("wayland-doma-0"),
            );
            app
        };
        let paste = |session: &Session| {
            let mut paste = app(session, "wl-paste");
            let said = paste.arg("--no-newline").stdout(Stdio::piped()).output();
            String::from_utf8(said.unwrap().stdout).unwrap()
        };
        let (session, _) = stays.desktop();
        let dialog = Ends(
            app(&session, "zenity")
                .args(["--info", "--text", "Still here"])
                .env("GSK_RENDERER", "cairo")
                .spawn()
                .unwrap(),
        );
        let window = opened(&session);
        let pid = session.call(move |state| state.windows.info(window).unwrap().pid);
        assert_eq!(pid, Some(dialog.0.id()), "not the proxy");
        drop(dialog);
        session.until("its window closes", |notice| {
            *notice == Notice::WindowClosed(window)
        });
        // Its window is only there for a moment.
        let mut copied = Ends(
            app(&session, "wl-copy")
                .args(["--foreground", "from before"])
                .spawn()
                .unwrap(),
        );
        let window = opened(&session);
        session.until("it has copied", |notice| {
            *notice == Notice::WindowClosed(window)
        });
        assert_eq!(paste(&session), "from before");
        // Somebody copies something else, and the first one hears that it is over.
        let _second = Ends(
            app(&session, "wl-copy")
                .args(["--foreground", "new"])
                .spawn()
                .unwrap(),
        );
        assert!(copied.0.wait().unwrap().success());
        assert_eq!(paste(&session), "new");
    }

    #[test]
    fn a_gtk_dialog_takes_keys_and_clicks() {
        if !is_there("zenity") {
            return;
        }
        let session = Session::start("800x600");
        let answer = session.folder().join("answer");
        let _zenity = Ends(
            program(&session, "zenity")
                .args(["--entry", "--title", "Name", "--text", "What is it called?"])
                .env("WAYLAND_DISPLAY", session.socket())
                .env("GSK_RENDERER", "cairo")
                .stdout(std::fs::File::create(&answer).unwrap())
                .spawn()
                .unwrap(),
        );
        let id = opened(&session);
        assert!(session.call(move |state| state.windows.wm.active() == Some(id)));
        session.rest();
        session.tap(keys::A);
        session.tap(keys::B);
        session.tap(RETURN);
        session.until("the dialog closes", |notice| {
            *notice == Notice::WindowClosed(id)
        });
        let deadline = Instant::now() + PATIENCE;
        while std::fs::read_to_string(&answer).unwrap() != "ab\n" {
            assert!(
                Instant::now() < deadline,
                "{:?}",
                std::fs::read_to_string(&answer)
            );
            session.quiet(Duration::from_millis(5));
        }
    }

    /// Serves a page with a field, on the port that it returns. The page is green while the field has the focus. Return sends
    /// the text, and it comes back in the title.
    fn page_with_a_field() -> u16 {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let answer = |mut browser: TcpStream| {
            let (mut asked, mut byte) = (Vec::new(), [0]);
            while !asked.ends_with(b"\r\n\r\n") {
                match browser.read(&mut byte) {
                    Ok(1) => asked.push(byte[0]),
                    _ => return,
                }
            }
            let asked = String::from_utf8_lossy(&asked);
            let mut text = asked.split([' ', '=']).skip_while(|word| *word != "/?text");
            let title = match text.nth(1) {
                Some(text) => format!("Wrote {text}"),
                None => "Empty".into(),
            };
            let page = format!(
                "<!doctype html><title>{title}</title>\
                 <style>body {{ margin: 0 }} body:has(:focus) {{ background: #1ea03c }}</style>\
                 <form><input name=text autofocus></form>"
            );
            let _ = write!(
                browser,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                page.len()
            );
        };
        std::thread::spawn(move || {
            // A browser may open a line and never ask for anything.
            for browser in server.incoming().flatten() {
                std::thread::spawn(move || answer(browser));
            }
        });
        port
    }

    #[test]
    fn firefox_opens_a_page_and_takes_text() {
        if !is_there("firefox") {
            return;
        }
        let session = Session::start("1000x700");
        let profile = session.folder().join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        // Firefox throws away all input in the first 100 ms of a page, against pages that catch a click meant for the one
        // before. The last two lines turn that off, so a letter that is missing here was lost by the compositor. The file has
        // this name for Firefox, which only reads settings from it and runs nothing.
        std::fs::write(
            profile.join("user.js"),
            "user_pref(\"browser.shell.checkDefaultBrowser\", false);\n\
             user_pref(\"browser.aboutwelcome.enabled\", false);\n\
             user_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\n\
             user_pref(\"termsofuse.bypassNotification\", true);\n\
             user_pref(\"app.update.enabled\", false);\n\
             user_pref(\"network.proxy.type\", 1);\n\
             user_pref(\"network.proxy.http\", \"127.0.0.1\");\n\
             user_pref(\"network.proxy.http_port\", 9);\n\
             user_pref(\"network.proxy.ssl\", \"127.0.0.1\");\n\
             user_pref(\"network.proxy.ssl_port\", 9);\n\
             user_pref(\"dom.input_events.security.minTimeElapsedInMS\", 0);\n\
             user_pref(\"dom.input_events.security.minNumTicks\", 0);\n",
        )
        .unwrap();
        let _firefox = Ends(
            program(&session, "firefox")
                .args(["--no-remote", "--new-instance", "--profile"])
                .arg(&profile)
                .arg(format!("http://127.0.0.1:{}", page_with_a_field()))
                .env("WAYLAND_DISPLAY", session.socket())
                .env("MOZ_ENABLE_WAYLAND", "1")
                .env("MOZ_CRASHREPORTER_DISABLE", "1")
                .spawn()
                .unwrap(),
        );
        let id = opened(&session);
        let titled = |start: &'static str| {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let title = session
                    .call(move |state| state.windows.info(id).map(|info| info.title.to_string()));
                if title.as_ref().is_some_and(|title| title.starts_with(start)) {
                    return;
                }
                assert!(Instant::now() < deadline, "it is called {title:?}");
                session.quiet(Duration::from_millis(20));
            }
        };
        titled("Empty");
        let green = |session: &Session| {
            let picture = session.picture_of(id);
            picture.pixel(picture.width / 2, picture.height / 2) == Some([0x1e, 0xa0, 0x3c, 255])
        };
        let deadline = Instant::now() + PATIENCE;
        while !green(&session) {
            assert!(Instant::now() < deadline, "the field has no focus");
            session.quiet(Duration::from_millis(20));
        }
        session.tap(keys::A);
        session.tap(RETURN);
        titled("Wrote a");
        if let Some(folder) = std::env::var_os("DOMA_KEEP_PICTURES") {
            let picture = session.picture("HEADLESS-1");
            picture
                .save(&Path::new(&folder).join("firefox.png"))
                .unwrap();
        }
    }
}
