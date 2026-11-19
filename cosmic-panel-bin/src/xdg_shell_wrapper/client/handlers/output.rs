// SPDX-License-Identifier: MPL-2.0

use sctk::output::{Mode as c_Mode, OutputHandler, OutputInfo, OutputState};
use sctk::reexports::client::protocol::wl_output;
use sctk::reexports::client::protocol::wl_output::Subpixel as c_Subpixel;
use sctk::reexports::client::{Connection, QueueHandle};
use smithay::output::{Mode as s_Mode, Output, PhysicalProperties, Scale, Subpixel as s_Subpixel};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::Transform;
use tracing::{debug, error, info, warn};
use xdg_shell_wrapper_config::WrapperConfig;

use crate::xdg_shell_wrapper::client_state::ClientState;
use crate::xdg_shell_wrapper::server_state::ServerState;
use crate::xdg_shell_wrapper::shared_state::GlobalState;
use crate::xdg_shell_wrapper::space::WrapperSpace;

// Diagnostics for output globals advertised to applets: how many were created and
// removed over the panel's life. At warn so they reach the journal (the default filter).
static GLOBALS_CREATED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static GLOBALS_REMOVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Output globals disabled when their display went away, to remove at the next removal.
static RETIRED_GLOBALS: std::sync::Mutex<Vec<GlobalId>> = std::sync::Mutex::new(Vec::new());

fn globals() -> (usize, usize) {
    use std::sync::atomic::Ordering::Relaxed;
    (GLOBALS_CREATED.load(Relaxed), GLOBALS_REMOVED.load(Relaxed))
}

impl OutputHandler for GlobalState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.client_state.output_state
    }

    fn new_output(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let info = match self.output_state().info(&output) {
            Some(info) if info.name.is_some() => info,
            _ => return,
        };

        let GlobalState {
            client_state:
                ClientState {
                    compositor_state,
                    layer_state,
                    viewporter_state,
                    fractional_scaling_manager,
                    ..
                },
            server_state: ServerState { display_handle, .. },
            space,
            ..
        } = self;

        let config = space.config();
        let configured_outputs = match config.outputs() {
            xdg_shell_wrapper_config::WrapperOutput::All => info.name.iter().cloned().collect(),
            xdg_shell_wrapper_config::WrapperOutput::Name(list) => list,
        };

        if configured_outputs.iter().any(|configured| Some(configured) == info.name.as_ref()) {
            // construct a surface for an output if possible
            let s_output = c_output_as_s_output(display_handle, &info);

            self.client_state.outputs.push((output.clone(), s_output.0.clone(), s_output.1));
            let (created, removed) = globals();
            debug!(
                name = ?info.name,
                tracked = self.client_state.outputs.len(),
                created,
                removed,
                "output added; advertised to applets"
            );
            if let Err(err) = space.new_output(
                compositor_state,
                fractional_scaling_manager.as_ref(),
                viewporter_state.as_ref(),
                layer_state,
                conn,
                qh,
                Some(output),
                Some(s_output.0),
                Some(info),
            ) {
                warn!("{}", err);
            }
        }
    }

    fn update_output(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let info = match self.output_state().info(&output) {
            Some(info) if info.name.is_some() => info,
            _ => return,
        };

        let GlobalState {
            client_state:
                ClientState {
                    compositor_state,
                    layer_state,
                    fractional_scaling_manager,
                    viewporter_state,
                    ..
                },
            server_state: ServerState { display_handle, .. },
            space,
            ..
        } = self;

        let config = space.config();
        let configured_outputs = match config.outputs() {
            xdg_shell_wrapper_config::WrapperOutput::All => info.name.iter().cloned().collect(),
            xdg_shell_wrapper_config::WrapperOutput::Name(list) => list,
        };

        if configured_outputs.iter().any(|configured| Some(configured) == info.name.as_ref())
            && let Some(saved_output) = self.client_state.outputs.iter_mut().find(|o| o.0 == output)
        {
            sync_s_output(&saved_output.1, &info);
            let res = space.update_output(output.clone(), saved_output.1.clone(), info.clone());
            if let Err(err) = res {
                error!("{}", err);
            } else if matches!(res, Ok(false)) {
                let s_output = c_output_as_s_output(display_handle, &info);
                let (created, removed) = globals();
                debug!(
                    name = ?info.name,
                    created,
                    removed,
                    "output updated into a new panel; a second global was created for it"
                );

                if let Err(err) = space.new_output(
                    compositor_state,
                    fractional_scaling_manager.as_ref(),
                    viewporter_state.as_ref(),
                    layer_state,
                    conn,
                    qh,
                    Some(output),
                    Some(s_output.0),
                    Some(info),
                ) {
                    warn!("{}", err);
                }
            }
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        info!("output destroyed {:?}", &output);
        let info = match self.output_state().info(&output) {
            Some(info) if info.name.is_some() => info,
            _ => {
                debug!(?output, "output destroyed, but its info is gone; nothing removed");
                return;
            }
        };
        let GlobalState { space, .. } = self;

        let config = space.config();
        let configured_outputs = match config.outputs() {
            xdg_shell_wrapper_config::WrapperOutput::All => info.name.iter().cloned().collect(),
            xdg_shell_wrapper_config::WrapperOutput::Name(list) => list,
        };
        info!("output destroyed {:?}", info.name.as_ref());

        info!("configured outputs {:?}", &configured_outputs);

        if configured_outputs.iter().any(|configured| Some(configured) == info.name.as_ref())
            && let Some(saved_output) = self.client_state.outputs.iter().position(|o| o.0 == output)
        {
            let (c, s, global) = self.client_state.outputs.remove(saved_output);

            // Withdraw the output from the applets, or every applet started after this
            // keeps a wl_output for a display that is gone, and its popups never map.
            // Disabled now, freed at the next removal: a client may still be binding it.
            let dh = &self.server_state.display_handle;
            let mut retired = RETIRED_GLOBALS.lock().unwrap();
            for old in retired.drain(..) {
                dh.remove_global::<GlobalState>(old);
            }
            dh.disable_global::<GlobalState>(global.clone());
            retired.push(global);
            drop(retired);
            GLOBALS_REMOVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

            let (created, removed) = globals();
            debug!(
                name = ?info.name,
                tracked = self.client_state.outputs.len(),
                created,
                removed,
                "output destroyed; its global withdrawn from applets"
            );
            if let Err(err) = space.output_leave(c, s) {
                warn!("{}", err);
            }
        } else {
            debug!(name = ?info.name, "output destroyed, but not one the panel tracked");
        }
    }
}

/// convert client output to server output
pub fn c_output_as_s_output(dh: &DisplayHandle, info: &OutputInfo) -> (Output, GlobalId) {
    let s_output = Output::new(
        info.name.clone().unwrap_or_default(), // the name of this output,
        PhysicalProperties {
            size: info.physical_size.into(), // dimensions (width, height) in mm
            subpixel: match info.subpixel {
                c_Subpixel::None => s_Subpixel::None,
                c_Subpixel::HorizontalRgb => s_Subpixel::HorizontalRgb,
                c_Subpixel::HorizontalBgr => s_Subpixel::HorizontalBgr,
                c_Subpixel::VerticalRgb => s_Subpixel::VerticalRgb,
                c_Subpixel::VerticalBgr => s_Subpixel::VerticalBgr,
                _ => s_Subpixel::Unknown,
            }, // subpixel information
            make: info.make.clone(),         // make of the monitor
            model: info.model.clone(),       // model of the monitor
            serial_number: "Unknown".into(), // TODO wlr-output-management-unstable-v1.
        },
    );
    for c_Mode { dimensions, refresh_rate, current, preferred } in &info.modes {
        let s_mode = s_Mode { size: (*dimensions).into(), refresh: *refresh_rate };
        if *preferred {
            s_output.set_preferred(s_mode);
        }
        if *current {
            s_output.change_current_state(
                Some(s_mode),
                Some(Transform::Normal),
                Some(Scale::Integer(info.scale_factor)),
                Some(info.location.into()),
            )
        }
        s_output.add_mode(s_mode);
    }
    let s_output_global = s_output.create_global::<GlobalState>(dh);
    GLOBALS_CREATED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (s_output, s_output_global)
}

/// Brings the output the applets see up to date after the display changes mode, scale
/// or position. It was only set when the display appeared, so a display resized in
/// place - a remote session moving from a 1920x1200 client to a 4K one at 150% - kept
/// the dock laid out for the old size, off centre and half off the screen.
///
/// The scale is left alone: the panel sets it from the fractional scale its surfaces
/// are given. Setting the integer wl_output scale here (2 for 150%) left the background
/// drawn for a scale nothing renders at, and the panel turned transparent.
fn sync_s_output(s_output: &Output, info: &OutputInfo) {
    for c_Mode { dimensions, refresh_rate, current, preferred } in &info.modes {
        let s_mode = s_Mode { size: (*dimensions).into(), refresh: *refresh_rate };
        s_output.add_mode(s_mode);
        if *preferred {
            s_output.set_preferred(s_mode);
        }
        if *current {
            s_output.change_current_state(
                Some(s_mode),
                Some(Transform::Normal),
                None,
                Some(info.location.into()),
            )
        }
    }
}
