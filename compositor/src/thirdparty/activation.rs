//! `xdg_activation_v1`: a program asks for a window to come to the front.
//!
//! A program that is being used can make a token and hand it to another one, for example when a link in a chat opens the
//! browser. That token raises a window. A program that nobody is using gets a token as well, but its window is only marked, so
//! nothing takes the keyboard away while somebody types.

use std::time::Duration;

use smithay::{
    input::Seat,
    reexports::wayland_server::{
        DisplayHandle, Resource, backend::ClientId, protocol::wl_surface::WlSurface,
    },
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::{
    clients::{ClientState, Kind},
    state::State,
};

/// After this long, a person has gone on to something else.
const FRESH: Duration = Duration::from_secs(15);

/// Marks a token that comes from a click, a key or Doma itself.
struct Earned;

#[derive(Debug)]
pub struct Activation {
    state: XdgActivationState,
}

impl Activation {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        Activation {
            state: XdgActivationState::new::<State>(display),
        }
    }

    /// Tokens that nobody used are forgotten when the next one is made, so no timer is needed.
    fn forget_old(&mut self) {
        self.state
            .retain_tokens(|_, data| data.timestamp.elapsed() < FRESH);
    }
}

impl State {
    /// A token for a program that is about to start, or for one that was asked to show a window. For `XDG_ACTIVATION_TOKEN`.
    pub fn activation_token(&mut self, app: Option<&str>) -> String {
        let activation = &mut self.thirdparty.activation;
        activation.forget_old();
        let data = XdgActivationTokenData {
            app_id: app.map(str::to_owned),
            ..XdgActivationTokenData::default()
        };
        data.user_data.insert_if_missing_threadsafe(|| Earned);
        let (token, _) = activation.state.create_external_token(data);
        token.as_str().to_owned()
    }

    fn is_part_of_desktop(&self, client: &ClientId) -> bool {
        self.display_handle
            .backend_handle()
            .get_client_data(client.clone())
            .ok()
            .and_then(|data| data.downcast_arc::<ClientState>().ok())
            .is_some_and(|state| state.kind == Kind::Part)
    }

    /// Whether a person is using this program right now, and `data` names the event that shows it.
    fn has_earned(&self, data: &XdgActivationTokenData) -> bool {
        let Some(client) = &data.client_id else {
            return false;
        };
        if self.is_part_of_desktop(client) {
            return true;
        }
        let Some((serial, seat)) = &data.serial else {
            return false;
        };
        if Seat::from_resource(seat).as_ref() != Some(self.seat.handle()) {
            return false;
        }
        let owns = |surface: Option<WlSurface>| {
            surface
                .and_then(|surface| surface.client())
                .is_some_and(|other| other.id() == *client)
        };
        let keyboard = self.seat.keyboard();
        let pointer = self.seat.pointer();
        [
            (owns(keyboard.current_focus()), keyboard.last_enter()),
            (owns(pointer.current_focus()), pointer.last_enter()),
            (
                owns(self.seat.touched.clone()),
                self.seat.touch().last_down(),
            ),
        ]
        .into_iter()
        .any(|(owns, since)| owns && since.is_some_and(|since| serial.is_no_older_than(&since)))
    }
}

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.thirdparty.activation.state
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        if self.has_earned(&data) {
            data.user_data.insert_if_missing_threadsafe(|| Earned);
        }
        self.thirdparty.activation.forget_old();
        // Also without a reason. Using it then marks the window, which a refused token couldn't.
        true
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let counts = data.user_data.get::<Earned>().is_some() && data.timestamp.elapsed() < FRESH;
        // A window without a picture isn't there yet. It becomes active when it opens.
        let Some(window) = self.windows.of_surface(&surface) else {
            if counts {
                self.window_was_called(&surface);
            }
            return;
        };
        if counts {
            self.thirdparty.activation.state.remove_token(&token);
            // A click on a tray icon gave the taskbar the keyboard. The app needs it back.
            self.leave_taskbar();
            self.activate_window(window);
        } else {
            self.windows.wm.want_attention(window);
            self.windows_changed();
        }
    }
}
