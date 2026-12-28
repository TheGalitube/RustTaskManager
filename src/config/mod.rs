//! User settings, stored as JSON in `%LOCALAPPDATA%\RustTaskManager` or next to a portable EXE.
use crate::core::format::{Fmt, MemUnit, SpeedUnit, TempUnit};
use crate::core::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident => $key:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vm])* $v),+ }
        impl $name {
            pub const ALL: &[Self] = &[$(Self::$v),+];
            /// Translation key.
            pub fn key(self) -> &'static str { match self { $(Self::$v => $key),+ } }
        }
    };
}

choice!(Theme { #[default] System => "theme.system", Light => "theme.light", Dark => "theme.dark" });
choice!(LangChoice { #[default] System => "lang.system", En => "lang.en", De => "lang.de" });
choice!(
    /// How often data is sampled.
    Speed { High => "speed.high", #[default] Normal => "speed.normal", Low => "speed.low" }
);
choice!(
    /// Release channel: `main` carries stable releases, `dev` everything else including betas.
    Channel { #[default] Stable => "channel.stable", Beta => "channel.beta" }
);
choice!(Page {
    #[default]
    Processes => "page.processes",
    Performance => "page.performance",
    AppHistory => "page.history",
    Startup => "page.startup",
    Users => "page.users",
    Details => "page.details",
    Services => "page.services",
    Settings => "page.settings",
});

impl Page {
    /// Name used on the command line and in the settings file.
    pub fn from_name(n: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(n.to_lowercase())).ok()
    }
}

impl Speed {
    pub fn millis(self) -> u64 {
        match self {
            Self::High => 500,
            Self::Normal => 1000,
            Self::Low => 4000,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct WindowState {
    /// Physical outer position; validated against the monitors before use.
    pub x: i32,
    pub y: i32,
    /// Physical inner size.
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

/// Column layout of one table.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableState {
    pub sort: Option<(String, bool)>,
    /// Explicitly shown/hidden columns; everything else follows the defaults.
    pub visible: BTreeMap<String, bool>,
    pub widths: BTreeMap<String, f32>,
    /// Room there was when `widths` were chosen.
    pub base: Option<f32>,
    /// Column ids from left to right, if the user moved one.
    pub order: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Alert {
    pub enabled: bool,
    pub limit: f32,
}

impl Default for Alert {
    fn default() -> Self {
        Self { enabled: false, limit: 90.0 }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    pub cpu: Alert,
    pub memory: Alert,
    pub gpu: Alert,
    /// Degrees Celsius.
    pub temperature: Alert,
    /// Free space in percent.
    pub disk_space: Alert,
    /// A single process using more than this share of the CPU.
    pub process_cpu: Alert,
    /// The condition must hold this long before a notification is shown.
    pub hold_seconds: u32,
}

impl Default for Alerts {
    fn default() -> Self {
        let a = |limit| Alert { enabled: false, limit };
        Self {
            cpu: a(95.0),
            memory: a(90.0),
            gpu: a(98.0),
            temperature: a(85.0),
            disk_space: a(5.0),
            process_cpu: a(50.0),
            hold_seconds: 30,
        }
    }
}

impl Alerts {
    pub fn any(&self) -> bool {
        [&self.cpu, &self.memory, &self.gpu, &self.temperature, &self.disk_space, &self.process_cpu]
            .iter()
            .any(|a| a.enabled)
    }
}

choice!(MiniMetric {
    #[default]
    Cpu => "mini.cpu",
    Memory => "mini.memory",
    Gpu => "mini.gpu",
    Vram => "mini.vram",
    GpuTemp => "mini.gputemp",
    GpuCodec => "mini.codec",
    Download => "mini.down",
    Upload => "mini.up",
});

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Mini {
    pub open: bool,
    pub on_top: bool,
    pub opacity: f32,
    pub graphs: bool,
    pub metrics: Vec<MiniMetric>,
    pub window: Option<WindowState>,
}

impl Default for Mini {
    fn default() -> Self {
        use MiniMetric::*;
        Self {
            open: false,
            on_top: true,
            opacity: 0.95,
            graphs: true,
            metrics: vec![Cpu, Memory, Gpu, Vram, GpuTemp, Download, Upload],
            window: None,
        }
    }
}

/// Graph colours as RGB.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphColors {
    pub cpu: [u8; 3],
    pub memory: [u8; 3],
    pub disk: [u8; 3],
    pub network: [u8; 3],
    pub gpu: [u8; 3],
}

impl Default for GraphColors {
    /// The hues Windows uses, so the pages stay recognizable.
    fn default() -> Self {
        Self {
            cpu: [17, 125, 187],
            memory: [139, 18, 174],
            disk: [77, 166, 12],
            network: [167, 79, 1],
            gpu: [18, 142, 128],
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    pub search: String,
    pub run_task: String,
    pub refresh: String,
    pub pause: String,
    pub mini: String,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            search: "Ctrl+F".into(),
            run_task: "Ctrl+N".into(),
            refresh: "F5".into(),
            pause: "Ctrl+P".into(),
            mini: "Ctrl+M".into(),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: Theme,
    pub language: LangChoice,
    /// `None` follows Windows.
    pub accent: Option<[u8; 3]>,
    pub start_page: Page,
    pub speed: Speed,
    /// Overrides `speed` when set.
    pub interval_ms: Option<u64>,
    pub history_seconds: u32,
    pub temp_unit: TempUnit,
    pub speed_unit: SpeedUnit,
    pub mem_unit: MemUnit,
    pub always_on_top: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    /// Ask for administrator rights on every start.
    pub always_admin: bool,
    pub confirm: bool,
    pub highlight: bool,
    pub heatmap: bool,
    pub sensors: bool,
    /// Less work per second: lower rate, no sensors, no tree of details.
    pub gaming: bool,
    pub gaming_interval_ms: u64,
    pub record_history: bool,
    pub percent_values: bool,
    pub sidebar_open: bool,
    pub animations: bool,
    pub channel: Channel,
    pub auto_update_check: bool,
    /// Experimental: offer to run programs as another user.
    pub run_as: bool,
    pub alerts: Alerts,
    pub mini: Mini,
    pub graph_colors: GraphColors,
    pub shortcuts: Shortcuts,
    pub favorites: Vec<String>,
    pub tables: BTreeMap<String, TableState>,
    pub window: Option<WindowState>,
    pub expanded_categories: [bool; 3],
    pub group_processes: bool,
    pub per_core_graphs: bool,
    /// There was no settings file yet.
    #[serde(skip)]
    pub first_start: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: LangChoice::System,
            accent: None,
            start_page: Page::Processes,
            speed: Speed::Normal,
            interval_ms: None,
            history_seconds: 60,
            temp_unit: TempUnit::Celsius,
            speed_unit: SpeedUnit::Bits,
            mem_unit: MemUnit::Auto,
            always_on_top: false,
            minimize_to_tray: false,
            close_to_tray: false,
            start_minimized: false,
            always_admin: false,
            confirm: true,
            highlight: true,
            heatmap: true,
            sensors: true,
            gaming: false,
            gaming_interval_ms: 3000,
            record_history: true,
            percent_values: false,
            sidebar_open: true,
            animations: true,
            // Whoever runs a beta wants to hear about the next one.
            channel: if crate::integration::updates::VERSION.contains('-') { Channel::Beta } else { Channel::Stable },
            auto_update_check: false,
            run_as: false,
            alerts: Alerts::default(),
            mini: Mini::default(),
            graph_colors: GraphColors::default(),
            shortcuts: Shortcuts::default(),
            favorites: Vec::new(),
            tables: BTreeMap::new(),
            window: None,
            expanded_categories: [true; 3],
            group_processes: true,
            per_core_graphs: false,
            first_start: false,
        }
    }
}

pub const HISTORY_CHOICES: [u32; 5] = [60, 300, 900, 1800, 3600];

impl Config {
    pub fn interval(&self) -> std::time::Duration {
        let ms = self.interval_ms.unwrap_or(self.speed.millis()).clamp(250, 60_000);
        let ms = if self.gaming { ms.max(self.gaming_interval_ms.clamp(1000, 60_000)) } else { ms };
        std::time::Duration::from_millis(ms)
    }

    pub fn lang(&self) -> Lang {
        match self.language {
            LangChoice::En => Lang::En,
            LangChoice::De => Lang::De,
            LangChoice::System if crate::platform::windows::sysinfo::is_german() => Lang::De,
            LangChoice::System => Lang::En,
        }
    }

    pub fn fmt(&self) -> Fmt {
        Fmt { lang: self.lang(), temp: self.temp_unit, speed: self.speed_unit, mem: self.mem_unit }
    }

    /// Brings hand-edited or outdated values back into their valid ranges.
    pub fn sanitize(&mut self) {
        self.history_seconds = self.history_seconds.clamp(60, 3600);
        self.mini.opacity = self.mini.opacity.clamp(0.2, 1.0);
        self.alerts.hold_seconds = self.alerts.hold_seconds.clamp(5, 3600);
        for t in self.tables.values_mut() {
            t.widths.retain(|_, w| w.is_finite());
            t.widths.values_mut().for_each(|w| *w = w.clamp(30.0, 2000.0));
            t.base = t.base.filter(|b| b.is_finite());
        }
        self.mini.metrics.dedup();
    }
}

/// Where settings and history live.
#[derive(Clone, Debug)]
pub struct Paths {
    pub dir: PathBuf,
    pub portable: bool,
}

/// An empty file with this name next to the EXE switches to portable mode.
pub const PORTABLE_MARKER: &str = "RustTaskManager.portable";

impl Paths {
    pub fn detect() -> Self {
        if let Some(d) = std::env::var_os("RTM_CONFIG_DIR") {
            return Self { dir: d.into(), portable: false };
        }
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_owned));
        if let Some(d) = exe_dir
            && d.join(PORTABLE_MARKER).exists()
        {
            return Self { dir: d.join("RustTaskManager-Data"), portable: true };
        }
        let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        Self { dir: base.join("RustTaskManager"), portable: false }
    }
    pub fn config(&self) -> PathBuf {
        self.dir.join("config.json")
    }
    pub fn history(&self) -> PathBuf {
        self.dir.join("history.json")
    }
}

/// Loads settings. A damaged file is kept as `config.json.bad` and replaced by defaults.
pub fn load(path: &Path) -> Config {
    let mut c = match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Config::default()
        }),
        Err(e) => Config { first_start: e.kind() == std::io::ErrorKind::NotFound, ..Config::default() },
    };
    c.sanitize();
    c
}

pub fn save(path: &Path, c: &Config) -> std::io::Result<()> {
    crate::utils::write_atomic(path, &serde_json::to_vec_pretty(c)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rtm-{name}-{}", std::process::id()))
    }

    #[test]
    fn first_start_is_a_missing_file() {
        let d = temp("first");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("c.json");
        let c = load(&f);
        assert!(c.first_start);
        save(&f, &c).unwrap();
        assert!(!load(&f).first_start);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn roundtrip() {
        let f = temp("cfg").join("c.json");
        let mut c = Config { channel: Channel::Beta, history_seconds: 300, ..Default::default() };
        c.tables.entry("details".into()).or_default().sort = Some(("cpu".into(), true));
        save(&f, &c).unwrap();
        assert_eq!(load(&f), c);
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn old_files_get_defaults_and_bad_files_are_kept() {
        let d = temp("cfg2");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("c.json");
        std::fs::write(&f, r#"{"theme":"dark","removed_setting":1,"history_seconds":1}"#).unwrap();
        let c = load(&f);
        assert_eq!((c.theme, c.history_seconds, c.confirm), (Theme::Dark, 60, true));
        std::fs::write(&f, "{oops").unwrap();
        assert_eq!(load(&f), Config::default());
        assert!(d.join("c.json.bad").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn intervals() {
        let mut c = Config::default();
        assert_eq!(c.interval().as_millis(), 1000);
        c.interval_ms = Some(1);
        assert_eq!(c.interval().as_millis(), 250);
        c.gaming = true;
        assert_eq!(c.interval().as_millis(), 3000);
    }
}
