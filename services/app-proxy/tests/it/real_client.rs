//! An app that uses a real Wayland library, which counts its objects and reads its events in its own way.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::stage::*;

/// It draws a picture for each answer to its last one, as a video player does.
struct Player {
    surface: wl_surface::WlSurface,
    pool: wl_shm_pool::WlShmPool,
    sizes: Vec<(i32, i32)>,
    size: (i32, i32),
    drawn: Arc<AtomicU32>,
    wanted: u32,
}

impl Player {
    fn draw(&mut self, queue: &QueueHandle<Self>) {
        // A new buffer each time, and the last one goes as soon as it comes back.
        let buffer = self
            .pool
            .create_buffer(0, 4, 2, 16, wl_shm::Format::Argb8888, queue, ());
        self.surface.frame(queue, ());
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, 4, 2);
        self.surface.commit();
        self.drawn.fetch_add(1, Ordering::SeqCst);
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Player {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Player {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        state.draw(queue);
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for Player {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        buffer.destroy();
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Player {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.size = (width, height);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Player {
    fn event(
        state: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.sizes.push(state.size);
            if state.sizes.len() == 1 {
                state.draw(queue);
            }
        }
    }
}

delegate_noop!(Player: ignore wl_shm::WlShm);
delegate_noop!(Player: ignore wl_surface::WlSurface);
delegate_noop!(Player: ignore xdg_wm_base::XdgWmBase);
delegate_noop!(Player: wl_compositor::WlCompositor);
delegate_noop!(Player: wl_shm_pool::WlShmPool);

#[test]
fn a_video_goes_on_through_ten_compositors() {
    const EACH: u32 = 25;
    let stage = Stage::new();
    let path = stage.path();
    let drawn = Arc::new(AtomicU32::new(0));
    let (counts, (done, result)) = (drawn.clone(), mpsc::channel());
    let app = std::thread::spawn(move || {
        let socket = std::os::unix::net::UnixStream::connect(path).expect("the proxy listens");
        let connection = Connection::from_socket(socket).expect("a connection");
        let (globals, mut events) = registry_queue_init::<Player>(&connection).expect("globals");
        let queue = events.handle();
        let compositor: wl_compositor::WlCompositor =
            globals.bind(&queue, 4..=6, ()).expect("wl_compositor");
        let shm: wl_shm::WlShm = globals.bind(&queue, 1..=1, ()).expect("wl_shm");
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&queue, 1..=6, ()).expect("xdg_wm_base");
        let surface = compositor.create_surface(&queue, ());
        let xdg = shell.get_xdg_surface(&surface, &queue, ());
        let window = xdg.get_toplevel(&queue, ());
        window.set_title("A video".to_owned());
        surface.commit();
        let memory = file("a picture of the video, for as long as it takes");
        let pool = shm.create_pool(std::os::fd::AsFd::as_fd(&memory), 40, &queue, ());
        let mut player = Player {
            surface,
            pool,
            sizes: Vec::new(),
            size: (0, 0),
            drawn: counts,
            wanted: 10 * EACH,
        };
        while player.drawn.load(Ordering::SeqCst) < player.wanted {
            events
                .blocking_dispatch(&mut player)
                .expect("the connection stays");
        }
        connection.roundtrip().expect("the connection stays");
        done.send(player.sizes).expect("the test waits");
    });

    let mut titles = 0;
    let mut next = Some(stage.compositor(GLOBALS));
    let mut frames = 0;
    let mut serial = 0;
    while let Some(mut compositor) = next.take() {
        serial += 1;
        let enough = (frames / EACH + 1) * EACH;
        let mut last_buffer = 0;
        let mut callback = 0;
        // A real compositor in short: it gives each window a size, takes pictures and asks for more.
        while let Some(said) = compositor.read() {
            match said.name {
                "sync" => compositor.answer(said.words[0]),
                "set_title" => titles += 1,
                "frame" => callback = said.words[0],
                "attach" => last_buffer = said.words[0],
                "commit" if last_buffer == 0 => {
                    let (toplevel, xdg) = (
                        compositor.only("xdg_toplevel"),
                        compositor.only("xdg_surface"),
                    );
                    compositor.configure(toplevel, xdg, (100 + serial, 100), &[4], serial as u32);
                }
                "commit" => {
                    assert_ne!(callback, 0, "a picture without a question for the next one");
                    frames += 1;
                    if frames == enough && frames < 10 * EACH {
                        // Gone, with a picture and a question of the app in its hands.
                        break;
                    }
                    compositor.say(last_buffer, "release", &[]);
                    let answered = std::mem::take(&mut callback);
                    compositor.answer(answered);
                }
                _ => {}
            }
        }
        if frames < 10 * EACH {
            drop(compositor);
            next = Some(stage.compositor(GLOBALS));
        }
    }
    let sizes = result
        .recv_timeout(PATIENCE)
        .expect("the app has seen all pictures");
    assert_eq!(
        sizes,
        (1..=10)
            .map(|number| (100 + number, 100))
            .collect::<Vec<_>>()
    );
    assert_eq!(titles, 10);
    assert!(drawn.load(Ordering::SeqCst) >= 10 * EACH);
    app.join().expect("the app ends well");
}
