//! Workspaces over ext-workspace-v1, the standard Wayland protocol (labwc, sway, niri, …), for
//! compositors other than Hyprland. The compositor sends every workspace with its name and state
//! and a `done` after each batch of changes; on `done` the bar's list is rebuilt.
//!
//! The protocol doesn't say which workspaces hold windows, so none show as occupied: the strip
//! shows the active one among the rest.

use smithay_client_toolkit::reexports::client::{
    backend::ObjectData, globals::GlobalList, Connection, Proxy, QueueHandle,
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};

use crate::hypr::Workspaces;
use crate::App;

struct Entry {
    handle: ExtWorkspaceHandleV1,
    name: String,
    active: bool,
    hidden: bool,
}

pub struct ExtWs {
    mgr: ExtWorkspaceManagerV1,
    list: Vec<Entry>,
}

/// User data for the manager, its groups and its workspaces
pub struct Data;

impl ExtWs {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Option<Self> {
        let mgr = globals.bind::<ExtWorkspaceManagerV1, _, _>(qh, 1..=1, Data).ok()?;
        Some(Self { mgr, list: Vec::new() })
    }

    /// The bar's ids: a workspace named by a number has that id; the rest are numbered in order
    fn ids(&self) -> Vec<(i32, &Entry)> {
        self.list
            .iter()
            .filter(|e| !e.hidden)
            .enumerate()
            .map(|(i, e)| (e.name.trim().parse().unwrap_or(i as i32 + 1), e))
            .collect()
    }

    pub fn workspaces(&self) -> Workspaces {
        let active = self.ids().iter().find(|(_, e)| e.active).map_or(0, |(id, _)| *id);
        Workspaces { occupied: Vec::new(), active, per_monitor: Vec::new() }
    }

    pub fn focus(&self, id: i32) {
        if let Some((_, e)) = self.ids().into_iter().find(|(i, _)| *i == id) {
            e.handle.activate();
            self.mgr.commit();
        }
    }

    /// The next (`step` 1) or previous (-1) workspace, wrapping
    pub fn step(&self, step: i32) {
        let ids = self.ids();
        let Some(at) = ids.iter().position(|(_, e)| e.active) else { return };
        let n = ids.len() as i32;
        let (_, e) = &ids[(at as i32 + step).rem_euclid(n) as usize];
        e.handle.activate();
        self.mgr.commit();
    }
}

impl smithay_client_toolkit::dispatch2::Dispatch2<ExtWorkspaceManagerV1, App> for Data {
    fn event(&self, app: &mut App, _: &ExtWorkspaceManagerV1, ev: ext_workspace_manager_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        let Some(ws) = app.ext_ws.as_mut() else { return };
        match ev {
            ext_workspace_manager_v1::Event::Workspace { workspace } => {
                ws.list.push(Entry { handle: workspace, name: String::new(), active: false, hidden: false })
            }
            ext_workspace_manager_v1::Event::Done => {
                let w = ws.workspaces();
                app.set_workspaces(w);
            }
            ext_workspace_manager_v1::Event::Finished => app.ext_ws = None,
            _ => {}
        }
    }

    fn event_created_child(opcode: u16, qh: &QueueHandle<App>) -> std::sync::Arc<dyn ObjectData> {
        match opcode {
            ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => qh.make_data::<ExtWorkspaceGroupHandleV1, _>(Data),
            ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => qh.make_data::<ExtWorkspaceHandleV1, _>(Data),
            _ => panic!("ext_workspace_manager_v1: unknown child opcode {opcode}"),
        }
    }
}

impl smithay_client_toolkit::dispatch2::Dispatch2<ExtWorkspaceGroupHandleV1, App> for Data {
    fn event(&self, _: &mut App, group: &ExtWorkspaceGroupHandleV1, ev: ext_workspace_group_handle_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        if let ext_workspace_group_handle_v1::Event::Removed = ev {
            group.destroy();
        }
    }
}

impl smithay_client_toolkit::dispatch2::Dispatch2<ExtWorkspaceHandleV1, App> for Data {
    fn event(&self, app: &mut App, handle: &ExtWorkspaceHandleV1, ev: ext_workspace_handle_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        let Some(ws) = app.ext_ws.as_mut() else { return };
        let Some(i) = ws.list.iter().position(|e| e.handle.id() == handle.id()) else { return };
        match ev {
            ext_workspace_handle_v1::Event::Name { name } => ws.list[i].name = name,
            ext_workspace_handle_v1::Event::State { state } => {
                let s = state.into_result().unwrap_or(ext_workspace_handle_v1::State::empty());
                ws.list[i].active = s.contains(ext_workspace_handle_v1::State::Active);
                ws.list[i].hidden = s.contains(ext_workspace_handle_v1::State::Hidden);
            }
            ext_workspace_handle_v1::Event::Removed => {
                ws.list.remove(i).handle.destroy();
            }
            _ => {}
        }
    }
}
