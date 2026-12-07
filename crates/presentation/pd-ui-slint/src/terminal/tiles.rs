//! Where a terminal can open (U5's New terminal sheet and the "New
//! terminals open in" setting): this device's own shell first, then each
//! installed environment that can run here.

use pd_app::AppSnapshot;
use pd_install::EnvId;
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, PdTerminal, TerminalEnvTile};

/// One installed environment, as a tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestTile {
    pub id: EnvId,
    pub name: String,
    pub detail: String,
}

/// The tiles from a snapshot (the device's tile is added by the window,
/// which knows the device's environment).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TilesViewModel {
    pub guests: Vec<GuestTile>,
    /// The default environment; `None` is the device's own.
    pub default: Option<EnvId>,
}

/// What a tile opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileTarget {
    Device,
    Guest(EnvId),
}

impl TilesViewModel {
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        let envs = &snapshot.environments;
        if !envs.can_open {
            return Self::default();
        }
        Self {
            guests: envs
                .installed
                .iter()
                .map(|r| GuestTile {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    detail: if r.tools_at.is_some() {
                        format!("Linux {} · developer tools", r.version)
                    } else {
                        format!("Linux {}", r.version)
                    },
                })
                .collect(),
            default: envs.default_env.clone(),
        }
    }

    /// The target of tile `index`, with the device's tile first when there
    /// is one.
    #[must_use]
    pub fn target(&self, index: usize, has_device: bool) -> Option<TileTarget> {
        match (has_device, index) {
            (true, 0) => Some(TileTarget::Device),
            (true, i) => self
                .guests
                .get(i - 1)
                .map(|g| TileTarget::Guest(g.id.clone())),
            (false, i) => self.guests.get(i).map(|g| TileTarget::Guest(g.id.clone())),
        }
    }

    /// The default's tile.
    #[must_use]
    pub fn default_index(&self, has_device: bool) -> usize {
        let offset = usize::from(has_device);
        self.default
            .as_ref()
            .and_then(|id| self.guests.iter().position(|g| &g.id == id))
            .map_or(0, |i| i + offset)
    }

    /// UI thread only.
    pub(crate) fn apply(&self, window: &AppWindow) {
        let device = super::workspace::device_tile();
        let mut tiles: Vec<TerminalEnvTile> = Vec::new();
        if let Some((name, kind)) = &device {
            tiles.push(TerminalEnvTile {
                name: SharedString::from(if *kind == 2 {
                    "Remote machine"
                } else {
                    "This device"
                }),
                detail: SharedString::from(name.as_str()),
                kind: *kind,
            });
        }
        tiles.extend(self.guests.iter().map(|g| TerminalEnvTile {
            name: SharedString::from(g.name.as_str()),
            detail: SharedString::from(g.detail.as_str()),
            kind: 1,
        }));
        let t = window.global::<PdTerminal<'_>>();
        let len = i32::try_from(tiles.len()).unwrap_or(i32::MAX);
        let default = i32::try_from(self.default_index(device.is_some())).unwrap_or(0);
        t.set_env_tiles(ModelRc::new(VecModel::from(tiles)));
        t.set_default_env(default);
        if t.get_new_env() >= len {
            t.set_new_env(default);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> EnvId {
        EnvId::new(s).expect("id")
    }

    #[test]
    fn the_device_comes_first_and_the_default_is_found() {
        let vm = TilesViewModel {
            guests: vec![
                GuestTile {
                    id: id("ubuntu-2404"),
                    name: "Ubuntu".into(),
                    detail: String::new(),
                },
                GuestTile {
                    id: id("debian12"),
                    name: "Debian".into(),
                    detail: String::new(),
                },
            ],
            default: Some(id("debian12")),
        };
        assert_eq!(vm.target(0, true), Some(TileTarget::Device));
        assert_eq!(
            vm.target(1, true),
            Some(TileTarget::Guest(id("ubuntu-2404")))
        );
        assert_eq!(
            vm.target(0, false),
            Some(TileTarget::Guest(id("ubuntu-2404")))
        );
        assert_eq!(vm.target(3, true), None);
        assert_eq!(vm.default_index(true), 2);
        assert_eq!(vm.default_index(false), 1);
        let none = TilesViewModel {
            default: None,
            ..vm
        };
        assert_eq!(none.default_index(true), 0);
    }
}
