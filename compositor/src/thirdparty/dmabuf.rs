//! `zwp_linux_dmabuf_v1` and `wp_linux_drm_syncobj_v1`: pictures that stay in the memory of the graphics card.
//!
//! Only offered if there is a graphics card that draws. Apps are told which formats it can use, and for a window that fills a
//! display also which ones the display can show without another copy. A picture is used once the graphics card has finished it:
//! until then, everything stays as it was, and nothing waits.

use smithay::{
    backend::{allocator::dmabuf::Dmabuf, drm::DrmDeviceFd},
    reexports::{
        calloop::Interest,
        wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::{
            BufferAssignment, CompositorHandler, SurfaceAttributes, add_blocker,
            add_pre_commit_hook, with_states,
        },
        dmabuf::{
            DmabufFeedback, DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState,
            ImportNotifier, get_dmabuf,
        },
        drm_syncobj::{
            DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd,
        },
    },
};

use crate::{backend::Gpu, state::State};

#[derive(Debug)]
pub struct Memory {
    state: DmabufState,
    global: Option<DmabufGlobal>,
    sync: Option<DrmSyncobjState>,
}

impl Default for Memory {
    fn default() -> Self {
        Memory {
            state: DmabufState::new(),
            global: None,
            sync: None,
        }
    }
}

fn feedback(gpu: &Gpu, scanout: Option<Gpu>) -> Option<DmabufFeedback> {
    let mut builder = DmabufFeedbackBuilder::new(gpu.device, gpu.formats.iter().copied());
    if let Some(scanout) = scanout {
        // Only what can also be drawn, for the moment when a menu lies over the window.
        let both = scanout.formats.iter().copied();
        let both = both.filter(|format| gpu.formats.contains(format));
        builder =
            builder.add_preference_tranche(scanout.device, TrancheFlags::Scanout, both, 3..=6);
    }
    builder
        .build()
        .inspect_err(|error| tracing::warn!("Apps can't use the graphics card: {error}"))
        .ok()
}

pub(super) fn start(state: &mut State) {
    let Some(backend) = &mut state.backend else {
        return;
    };
    let sync = backend.sync_device();
    let Some(gpu) = backend.gpu() else {
        return;
    };
    if let Some(feedback) = feedback(&gpu, None) {
        let memory = &mut state.thirdparty.dmabuf;
        let global = memory
            .state
            .create_global_with_default_feedback::<State>(&state.display_handle, &feedback);
        memory.global = Some(global);
    }
    if let Some(device) = sync {
        state.offer_sync(device);
    }
}

/// A new picture counts once the graphics card is done with it.
pub(super) fn wait_for_pictures(surface: &WlSurface) {
    add_pre_commit_hook::<State, _>(surface, |state, _, surface| {
        let (picture, ready) = with_states(surface, |states| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let picture = match &attributes.pending().buffer {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                _ => None,
            };
            let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
            (picture, sync.pending().acquire_point.clone())
        });
        let (Some(picture), Some(client)) = (picture, surface.client()) else {
            return;
        };
        let cleared = move |state: &mut State| {
            let display = state.display_handle.clone();
            state
                .client_compositor_state(&client)
                .blocker_cleared(state, &display);
        };
        // Either the app says when it is ready, or the picture itself knows.
        if let Some(ready) = ready {
            if let Ok((blocker, source)) = ready.generate_blocker() {
                let watched = state
                    .loop_handle
                    .insert_source(source, move |(), _, state| {
                        cleared(state);
                        Ok(())
                    });
                if watched.is_ok() {
                    add_blocker(surface, blocker);
                }
            }
        } else if let Ok((blocker, source)) = picture.generate_blocker(Interest::READ) {
            let watched = state
                .loop_handle
                .insert_source(source, move |(), _, state| {
                    cleared(state);
                    Ok(())
                });
            if watched.is_ok() {
                add_blocker(surface, blocker);
            }
        }
    });
}

impl State {
    fn offer_sync(&mut self, device: DrmDeviceFd) {
        if supports_syncobj_eventfd(&device) {
            let sync = DrmSyncobjState::new::<State>(&self.display_handle, device);
            self.thirdparty.dmabuf.sync = Some(sync);
        }
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.thirdparty.dmabuf.state
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, picture: Dmabuf, notifier: ImportNotifier) {
        let usable = self
            .backend
            .as_mut()
            .is_some_and(|backend| backend.import(&picture));
        if usable {
            // It fails only if the app is gone.
            let _ = notifier.successful::<State>();
        } else {
            notifier.failed();
        }
    }

    fn new_surface_feedback(
        &mut self,
        surface: &WlSurface,
        _: &DmabufGlobal,
    ) -> Option<DmabufFeedback> {
        let output = self.expected_display(surface)?;
        let backend = self.backend.as_mut()?;
        let gpu = backend.gpu()?;
        feedback(&gpu, Some(backend.direct(&output)?))
    }
}

impl DrmSyncobjHandler for State {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.thirdparty.dmabuf.sync.as_mut()
    }
}
