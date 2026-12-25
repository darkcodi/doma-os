//! `wl_compositor` and `wl_subcompositor`: surfaces, and what happens when one of them has a new picture.

use smithay::{
    backend::renderer::utils::on_commit_buffer_handler,
    reexports::wayland_server::{Client, protocol::wl_surface::WlSurface},
    wayland::compositor::{
        CompositorClientState, CompositorHandler, CompositorState, get_parent, is_sync_subsurface,
    },
};

use crate::{clients::ClientState, state::State};

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        // Every client is inserted by `State::add_client`, which gives it this data.
        &client
            .get_data::<ClientState>()
            .expect("a client that wasn't added with State::add_client")
            .compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        crate::thirdparty::new_surface(self, surface);
    }

    fn commit(&mut self, surface: &WlSurface) {
        // Has to come first: it takes the new picture over. Without it nothing is ever drawn.
        on_commit_buffer_handler::<State>(surface);
        if is_sync_subsurface(surface) {
            // Shows together with its parent.
            return;
        }
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.popups.commit(surface);
        if !self.toplevel_committed(&root, surface) && !self.popup_committed(&root) {
            self.cursor_committed(&root);
            self.dragged_committed(&root);
            self.cover_committed(&root);
            crate::desktop::committed(self, &root);
        }
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.surface_gone(surface);
    }
}
