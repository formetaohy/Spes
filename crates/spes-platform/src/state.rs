use std::fs;
use std::path::Path;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};

const MIN_VISIBLE: i32 = 48;

#[derive(Clone, Debug, PartialEq)]
pub struct WindowConstraints {
    pub min_size: Option<(f32, f32)>,
    pub max_size: Option<(f32, f32)>,
    pub resizable: bool,
    pub always_on_top: bool,
    pub close_action: Option<String>,
}

impl Default for WindowConstraints {
    fn default() -> Self {
        Self {
            min_size: None,
            max_size: None,
            resizable: true,
            always_on_top: false,
            close_action: None,
        }
    }
}

impl WindowConstraints {
    pub fn validate(&self) {
        for (kind, size) in [("minimum", self.min_size), ("maximum", self.max_size)] {
            if let Some((width, height)) = size {
                assert!(
                    width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0,
                    "a window {kind} size is a finite positive logical size"
                );
            }
        }
        if let (Some((min_width, min_height)), Some((max_width, max_height))) =
            (self.min_size, self.max_size)
        {
            assert!(
                min_width <= max_width && min_height <= max_height,
                "a window maximum size is not smaller than its minimum size"
            );
        }
        if let Some(action) = &self.close_action {
            assert!(
                !action.is_empty(),
                "a window close handler names a non-empty action"
            );
        }
    }

    pub fn clamp(&self, width: f32, height: f32) -> (f32, f32) {
        let (mut width, mut height) = (width, height);
        if let Some((min_width, min_height)) = self.min_size {
            width = width.max(min_width);
            height = height.max(min_height);
        }
        if let Some((max_width, max_height)) = self.max_size {
            width = width.min(max_width);
            height = height.min(max_height);
        }
        (width, height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorRect {
    pub position: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    pub logical_size: LogicalSize<f64>,
    pub position: Option<PhysicalPosition<i32>>,
    pub maximized: bool,
}

impl WindowState {
    pub fn load(path: &Path) -> Option<Self> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => panic!("window state {} cannot be read: {error}", path.display()),
        };
        let table: toml::Table = toml::from_str(&text).expect("saved window state is valid TOML");
        let width = number(&table, "width");
        let height = number(&table, "height");
        assert!(
            width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0,
            "saved window size is finite and positive"
        );
        let maximized = table
            .get("maximized")
            .unwrap_or_else(|| panic!("window state is missing maximized"))
            .as_bool()
            .expect("window state maximized is a bool");
        let position = match (table.get("position_x"), table.get("position_y")) {
            (None, None) => None,
            (Some(x), Some(y)) => Some(PhysicalPosition::new(
                integer(x, "position_x"),
                integer(y, "position_y"),
            )),
            _ => panic!("window state position declares both coordinates"),
        };
        Some(Self {
            logical_size: LogicalSize::new(width, height),
            position,
            maximized,
        })
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).expect("the window state directory is created");
        }
        let mut text = format!(
            "width = {}\nheight = {}\nmaximized = {}\n",
            self.logical_size.width, self.logical_size.height, self.maximized
        );
        if let Some(position) = self.position {
            text.push_str(&format!(
                "position_x = {}\nposition_y = {}\n",
                position.x, position.y
            ));
        }
        fs::write(path, text).expect("the window state file is written");
    }
}

pub fn clamp_position(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    monitors: &[MonitorRect],
) -> PhysicalPosition<i32> {
    if monitors.is_empty() {
        return position;
    }
    let width = i32::try_from(size.width).unwrap_or(i32::MAX);
    let height = i32::try_from(size.height).unwrap_or(i32::MAX);
    let visible = monitors.iter().any(|monitor| {
        let right = monitor
            .position
            .x
            .saturating_add(i32::try_from(monitor.size.width).unwrap_or(i32::MAX));
        let bottom = monitor
            .position
            .y
            .saturating_add(i32::try_from(monitor.size.height).unwrap_or(i32::MAX));
        let overlap_x = position
            .x
            .saturating_add(width)
            .min(right)
            .saturating_sub(position.x.max(monitor.position.x));
        let overlap_y = position
            .y
            .saturating_add(height)
            .min(bottom)
            .saturating_sub(position.y.max(monitor.position.y));
        overlap_x >= MIN_VISIBLE.min(width) && overlap_y >= MIN_VISIBLE.min(height)
    });
    if visible {
        return position;
    }
    let monitor = monitors[0];
    let monitor_width = i32::try_from(monitor.size.width).unwrap_or(i32::MAX);
    let monitor_height = i32::try_from(monitor.size.height).unwrap_or(i32::MAX);
    let x = monitor.position.x + (monitor_width - width) / 2;
    let y = monitor.position.y + (monitor_height - height) / 2;
    PhysicalPosition::new(x.max(monitor.position.x), y.max(monitor.position.y))
}

fn number(table: &toml::Table, key: &str) -> f64 {
    let value = table
        .get(key)
        .unwrap_or_else(|| panic!("window state is missing {key}"));
    match value {
        toml::Value::Float(value) => *value,
        toml::Value::Integer(value) => *value as f64,
        other => panic!("window state {key} is numeric, found {other:?}"),
    }
}

fn integer(value: &toml::Value, key: &str) -> i32 {
    match value {
        toml::Value::Integer(value) => {
            i32::try_from(*value).unwrap_or_else(|_| panic!("window state {key} fits in i32"))
        }
        other => panic!("window state {key} is an integer, found {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_state_round_trips_through_toml() {
        let directory =
            std::env::temp_dir().join(format!("spes-window-state-{}", std::process::id()));
        let path = directory.join("state.toml");
        let state = WindowState {
            logical_size: LogicalSize::new(960.0, 540.0),
            position: Some(PhysicalPosition::new(-320, 148)),
            maximized: true,
        };
        state.save(&path);
        let loaded = WindowState::load(&path).expect("the saved state loads");
        assert_eq!(loaded, state);
        assert_eq!(WindowState::load(&directory.join("absent.toml")), None);
        fs::remove_dir_all(&directory).expect("the temporary state directory is removed");
    }

    #[test]
    fn offscreen_positions_are_recentered_on_the_primary_monitor() {
        let monitors = [
            MonitorRect {
                position: PhysicalPosition::new(0, 0),
                size: PhysicalSize::new(1920, 1080),
            },
            MonitorRect {
                position: PhysicalPosition::new(1920, 0),
                size: PhysicalSize::new(2560, 1440),
            },
        ];
        let size = PhysicalSize::new(800, 600);
        let visible = PhysicalPosition::new(2200, 100);
        assert_eq!(clamp_position(visible, size, &monitors), visible);
        let offscreen = PhysicalPosition::new(-4000, 50);
        assert_eq!(
            clamp_position(offscreen, size, &monitors),
            PhysicalPosition::new(560, 240)
        );
        let tiny_overlap = PhysicalPosition::new(1920 + 2560 - 16, 400);
        assert_eq!(
            clamp_position(tiny_overlap, size, &monitors),
            PhysicalPosition::new(560, 240)
        );
        assert_eq!(clamp_position(offscreen, size, &[]), offscreen);
    }

    #[test]
    fn window_constraints_validate_and_clamp_logical_sizes() {
        let constraints = WindowConstraints {
            min_size: Some((320.0, 200.0)),
            max_size: Some((960.0, 720.0)),
            resizable: false,
            always_on_top: true,
            close_action: Some("confirm".to_string()),
        };
        constraints.validate();
        assert_eq!(constraints.clamp(200.0, 150.0), (320.0, 200.0));
        assert_eq!(constraints.clamp(1280.0, 1024.0), (960.0, 720.0));
        assert_eq!(constraints.clamp(640.0, 480.0), (640.0, 480.0));
    }
}
