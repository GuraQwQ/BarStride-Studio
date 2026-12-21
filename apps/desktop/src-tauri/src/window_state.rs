use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

use barstride_studio::project::write_file;
use serde::{Deserialize, Serialize};
use tauri::{PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub struct WindowState {
    path: PathBuf,
    current: Option<SavedWindow>,
    last_saved: Option<SavedWindow>,
}

impl WindowState {
    pub fn load(data: &Path) -> Self {
        let path = data.join("window-state.json");
        let saved = File::open(&path)
            .ok()
            .and_then(|file| serde_json::from_reader::<_, SavedWindow>(std::io::BufReader::new(file)).ok())
            .filter(|state| state.width > 0 && state.height > 0);
        Self { path, current: saved, last_saved: saved }
    }

    pub fn apply(&mut self, window: &WebviewWindow, min_logical: (f64, f64)) {
        // 首次启动无历史记录时默认最大化，同时保留居中还原尺寸。
        let Some(saved) = self.current else {
            self.capture_normal(window, true);
            let _ = window.maximize();
            let _ = window.show();
            return;
        };

        let monitors = monitor_work_areas(window);
        let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
        let min_size = (
            (min_logical.0 * scale).round().max(1.0) as u32,
            (min_logical.1 * scale).round().max(1.0) as u32,
        );
        let candidate = Bounds {
            x: saved.x,
            y: saved.y,
            width: saved.width,
            height: saved.height,
        };

        if let Some(fitted) = fit_to_monitors(candidate, &monitors, min_size) {
            let _ = window.set_position(Position::Physical(PhysicalPosition::new(fitted.x, fitted.y)));
            let _ = window.set_size(Size::Physical(PhysicalSize::new(fitted.width, fitted.height)));
            self.current = Some(SavedWindow {
                x: fitted.x,
                y: fitted.y,
                width: fitted.width,
                height: fitted.height,
                maximized: saved.maximized,
            });
        } else {
            self.capture_normal(window, saved.maximized);
        }

        if saved.maximized {
            let _ = window.maximize();
        }
        let _ = window.show();
    }

    pub fn capture(&mut self, window: &WebviewWindow) {
        if window.is_minimized().unwrap_or(false) {
            return;
        }
        let maximized = window.is_maximized().unwrap_or(false);
        if maximized {
            if let Some(state) = &mut self.current {
                state.maximized = true;
            }
            return;
        }
        self.capture_normal(window, false);
    }

    pub fn save(&mut self) {
        let Some(state) = self.current else { return };
        if self.last_saved == Some(state) {
            return;
        }
        let Some(directory) = self.path.parent() else { return };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        if write_file(&self.path, |file| Ok(serde_json::to_writer_pretty(file, &state)?)).is_ok() {
            self.last_saved = Some(state);
        }
    }

    fn capture_normal(&mut self, window: &WebviewWindow, maximized: bool) {
        let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let candidate = Bounds { x: pos.x, y: pos.y, width: size.width, height: size.height };
        let monitors = monitor_work_areas(window);
        if !maximized && self.current.is_some() && looks_maximized(candidate, &monitors) {
            return;
        }
        self.current = Some(SavedWindow {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized,
        });
    }
}

fn monitor_work_areas(window: &WebviewWindow) -> Vec<Bounds> {
    window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|monitor| {
            let area = monitor.work_area();
            Bounds {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .collect()
}

fn looks_maximized(bounds: Bounds, monitors: &[Bounds]) -> bool {
    // Windows 切最大化瞬间可能先触发一次偏移 (-8,-8) 的移动/缩放事件，再置位 IsZoomed。
    monitors.iter().any(|area| {
        bounds.x <= area.x - 4
            && bounds.y <= area.y - 4
            && bounds.width >= area.width
            && bounds.height + 64 >= area.height
    })
}

fn overlap(a: Bounds, b: Bounds) -> (i64, i64) {
    let left = i64::from(a.x).max(i64::from(b.x));
    let right = (i64::from(a.x) + i64::from(a.width)).min(i64::from(b.x) + i64::from(b.width));
    let top = i64::from(a.y).max(i64::from(b.y));
    let bottom = (i64::from(a.y) + i64::from(a.height)).min(i64::from(b.y) + i64::from(b.height));
    ((right - left).max(0), (bottom - top).max(0))
}

pub fn fit_to_monitors(saved: Bounds, monitors: &[Bounds], min_size: (u32, u32)) -> Option<Bounds> {
    let target = monitors
        .iter()
        .copied()
        .filter_map(|monitor| {
            let (w, h) = overlap(saved, monitor);
            (w >= 80 && h >= 40).then_some((w * h, monitor))
        })
        .max_by_key(|(area, _)| *area)?
        .1;

    let min_w = min_size.0.min(target.width);
    let min_h = min_size.1.min(target.height);
    let width = saved.width.clamp(min_w, target.width);
    let height = saved.height.clamp(min_h, target.height);

    // 保留 Windows 隐形阴影边框在贴边时的少量负偏移，同时确保标题栏可拖拽。
    let shadow_margin = 16i64;
    let visible_x = i64::from(width).min(160);
    let min_x = i64::from(target.x) + visible_x - i64::from(width);
    let max_x = i64::from(target.x) + i64::from(target.width) - visible_x;
    let x = i64::from(saved.x).clamp(min_x.max(i64::from(target.x) - shadow_margin).min(max_x), max_x) as i32;

    let min_y = i64::from(target.y) - shadow_margin;
    let max_y = (i64::from(target.y) + i64::from(target.height) - 48).max(i64::from(target.y));
    let y = i64::from(saved.y).clamp(min_y, max_y) as i32;

    Some(Bounds { x, y, width, height })
}

#[cfg(test)]
mod tests {
    use super::{Bounds, SavedWindow, fit_to_monitors, looks_maximized};

    #[test]
    fn ignores_transient_windows_maximized_bounds() {
        let monitors = [Bounds { x: 0, y: 0, width: 1920, height: 1040 }];
        assert!(looks_maximized(Bounds { x: -8, y: -8, width: 1920, height: 1017 }, &monitors));
        assert!(!looks_maximized(Bounds { x: -7, y: 0, width: 960, height: 1040 }, &monitors));
        assert!(!looks_maximized(Bounds { x: 120, y: 70, width: 1164, height: 721 }, &monitors));
    }

    #[test]
    fn preserves_normal_and_snapped_bounds_on_primary_monitor() {
        let monitors = [Bounds { x: 0, y: 0, width: 1920, height: 1040 }];
        let snapped = Bounds { x: -7, y: 0, width: 960, height: 1040 };
        assert_eq!(fit_to_monitors(snapped, &monitors, (800, 560)), Some(snapped));
    }

    #[test]
    fn rejects_disconnected_secondary_monitor() {
        let monitors = [Bounds { x: 0, y: 0, width: 1920, height: 1040 }];
        let offscreen = Bounds { x: 2100, y: 80, width: 1280, height: 800 };
        assert_eq!(fit_to_monitors(offscreen, &monitors, (800, 560)), None);
    }

    #[test]
    fn clamps_oversized_window_and_titlebar_into_work_area() {
        let monitors = [Bounds { x: 0, y: 0, width: 1366, height: 728 }];
        let huge = Bounds { x: 100, y: -120, width: 1920, height: 1080 };
        let fitted = fit_to_monitors(huge, &monitors, (800, 560)).expect("应落回主屏工作区");
        assert_eq!((fitted.width, fitted.height), (1366, 728));
        assert!(fitted.y >= -16 && fitted.y <= 728 - 48);
    }

    #[test]
    fn selects_secondary_monitor_with_largest_overlap() {
        let monitors = [
            Bounds { x: 0, y: 0, width: 1920, height: 1040 },
            Bounds { x: 1920, y: 0, width: 2560, height: 1400 },
        ];
        let on_second = Bounds { x: 2000, y: 120, width: 1400, height: 900 };
        assert_eq!(fit_to_monitors(on_second, &monitors, (800, 560)), Some(on_second));
    }

    #[test]
    fn roundtrips_saved_window_json() {
        let state = SavedWindow { x: 120, y: 80, width: 1280, height: 800, maximized: true };
        let parsed: SavedWindow = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(parsed, state);
    }
}
