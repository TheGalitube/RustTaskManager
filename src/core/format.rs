//! Locale-aware number, size, rate and duration formatting.
use super::i18n::{Lang, t};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TempUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedUnit {
    #[default]
    Bits,
    Bytes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemUnit {
    /// Task Manager style: megabytes in lists.
    #[default]
    Auto,
    Mb,
    Gb,
}

/// Unit preferences plus the language's separators.
#[derive(Clone, Copy, Default, Debug)]
pub struct Fmt {
    pub lang: Lang,
    pub temp: TempUnit,
    pub speed: SpeedUnit,
    pub mem: MemUnit,
}

const KB: f64 = 1024.0;
const MB: f64 = KB * 1024.0;
const GB: f64 = MB * 1024.0;
const TB: f64 = GB * 1024.0;

impl Fmt {
    /// Fixed decimals with grouping, e.g. `1,234.5` or `1.234,5`.
    pub fn num(&self, v: f64, decimals: usize) -> String {
        let s = format!("{:.*}", decimals, v.abs());
        let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
        let (group, point) = if self.lang == Lang::De { ('.', ',') } else { (',', '.') };
        let mut out = String::with_capacity(s.len() + 4);
        if v < 0.0 && s.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
            out.push('-');
        }
        for (i, c) in int.chars().enumerate() {
            if i > 0 && (int.len() - i).is_multiple_of(3) {
                out.push(group);
            }
            out.push(c);
        }
        if !frac.is_empty() {
            out.push(point);
            out.push_str(frac);
        }
        out
    }

    pub fn int(&self, v: u64) -> String {
        self.num(v as f64, 0)
    }

    pub fn percent(&self, v: f32) -> String {
        format!("{}%", self.num(f64::from(v), 1))
    }

    pub fn percent0(&self, v: f32) -> String {
        format!("{}%", self.num(f64::from(v), 0))
    }

    /// Size with an automatic unit, e.g. `31.9 GB`.
    pub fn bytes(&self, v: u64) -> String {
        let f = v as f64;
        let (d, unit) = match f {
            _ if f >= TB => (TB, "TB"),
            _ if f >= GB => (GB, "GB"),
            _ if f >= MB => (MB, "MB"),
            _ if f >= KB => (KB, "KB"),
            _ => return format!("{v} B"),
        };
        let n = f / d;
        format!("{} {unit}", self.num(n, if n >= 100.0 { 0 } else { 1 }))
    }

    /// Memory figure for list columns.
    pub fn mem(&self, v: u64) -> String {
        match self.mem {
            MemUnit::Auto | MemUnit::Mb => format!("{} MB", self.num(v as f64 / MB, 1)),
            MemUnit::Gb => format!("{} GB", self.num(v as f64 / GB, 2)),
        }
    }

    pub fn kb(&self, v: u64) -> String {
        format!("{} K", self.int(v / 1024))
    }

    /// Disk throughput.
    pub fn rate(&self, bytes_per_s: f64) -> String {
        if bytes_per_s >= GB {
            format!("{} GB/s", self.num(bytes_per_s / GB, 1))
        } else if bytes_per_s >= 0.05 * MB || bytes_per_s <= 0.0 {
            format!("{} MB/s", self.num(bytes_per_s / MB, 1))
        } else {
            format!("{} KB/s", self.num(bytes_per_s / KB, 1))
        }
    }

    /// Network throughput in the preferred unit.
    pub fn net(&self, bytes_per_s: f64) -> String {
        match self.speed {
            SpeedUnit::Bytes => self.rate(bytes_per_s),
            SpeedUnit::Bits => self.bits(bytes_per_s * 8.0),
        }
    }

    /// Bits per second, decimal prefixes.
    pub fn bits(&self, b: f64) -> String {
        let (v, u, d) = if b >= 1e9 {
            (b / 1e9, "Gbps", 1)
        } else if b >= 1e6 {
            (b / 1e6, "Mbps", 1)
        } else {
            (b / 1e3, "Kbps", 0)
        };
        format!("{} {u}", self.num(v, d))
    }

    pub fn temp(&self, c: f32) -> String {
        match self.temp {
            TempUnit::Celsius => format!("{} °C", self.num(f64::from(c), 0)),
            TempUnit::Fahrenheit => format!("{} °F", self.num(f64::from(c) * 1.8 + 32.0, 0)),
        }
    }

    pub fn ghz(&self, mhz: u32) -> String {
        format!("{} GHz", self.num(f64::from(mhz) / 1000.0, 2))
    }

    /// `d:hh:mm:ss`
    pub fn uptime(&self, secs: u64) -> String {
        format!("{}:{:02}:{:02}:{:02}", secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60)
    }

    /// CPU time from 100 ns units as `h:mm:ss`.
    pub fn cpu_time(&self, t: i64) -> String {
        let s = (t.max(0) / 10_000_000) as u64;
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }

    pub fn opt<T>(&self, v: Option<T>, f: impl FnOnce(&Self, T) -> String) -> String {
        v.map_or_else(|| t("common.na").to_owned(), |v| f(self, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: Fmt = Fmt { lang: Lang::En, temp: TempUnit::Celsius, speed: SpeedUnit::Bits, mem: MemUnit::Auto };

    #[test]
    fn numbers() {
        let de = Fmt { lang: Lang::De, ..EN };
        assert_eq!(EN.num(1_234_567.891, 1), "1,234,567.9");
        assert_eq!(de.num(1_234_567.891, 1), "1.234.567,9");
        assert_eq!(EN.num(-0.01, 1), "0.0");
        assert_eq!(EN.num(-12.0, 0), "-12");
        assert_eq!(EN.int(999), "999");
    }

    #[test]
    fn sizes_and_rates() {
        assert_eq!(EN.bytes(512), "512 B");
        assert_eq!(EN.bytes(64 << 30), "64.0 GB");
        assert_eq!(EN.bytes(932 << 30), "932 GB");
        assert_eq!(EN.mem(1536 * 1024), "1.5 MB");
        assert_eq!(EN.rate(0.0), "0.0 MB/s");
        assert_eq!(EN.rate(10.0 * 1024.0), "10.0 KB/s");
        assert_eq!(EN.net(125_000.0), "1.0 Mbps");
        assert_eq!(Fmt { speed: SpeedUnit::Bytes, ..EN }.net(1024.0 * 1024.0), "1.0 MB/s");
    }

    #[test]
    fn durations_and_temperature() {
        assert_eq!(EN.uptime(90_061), "1:01:01:01");
        assert_eq!(EN.cpu_time(36_610_000_000), "1:01:01");
        assert_eq!(Fmt { temp: TempUnit::Fahrenheit, ..EN }.temp(100.0), "212 °F");
    }
}
