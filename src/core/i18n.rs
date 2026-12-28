//! Translations, embedded as JSON and looked up by key.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    En,
    De,
}

const EN: &str = include_str!("../../locales/en.json");
const DE: &str = include_str!("../../locales/de.json");

static CURRENT: AtomicU8 = AtomicU8::new(0);

type Table = HashMap<&'static str, &'static str>;

fn parse(src: &'static str) -> Table {
    // Embedded files are validated by the tests below, so a failure here is a build defect.
    let m: HashMap<String, String> = serde_json::from_str(src).unwrap_or_default();
    m.into_iter().map(|(k, v)| (&*k.leak(), &*v.leak())).collect()
}

fn table(lang: Lang) -> &'static Table {
    static TABLES: [OnceLock<Table>; 2] = [OnceLock::new(), OnceLock::new()];
    TABLES[lang as usize].get_or_init(|| parse(if lang == Lang::De { DE } else { EN }))
}

pub fn set_language(l: Lang) {
    CURRENT.store(l as u8, Ordering::Relaxed);
}

pub fn language() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::De as u8 { Lang::De } else { Lang::En }
}

/// Translated text for `key`; falls back to English, then to the key itself.
pub fn t(key: &'static str) -> &'static str {
    table(language()).get(key).or_else(|| table(Lang::En).get(key)).copied().unwrap_or(key)
}

/// Like [`t`], replacing `{0}`, `{1}`, … with `args`.
pub fn tf(key: &'static str, args: &[&str]) -> String {
    let mut s = t(key).to_owned();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn raw(s: &str) -> HashMap<String, String> {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn both_languages_have_the_same_keys_and_placeholders() {
        let (en, de) = (raw(EN), raw(DE));
        let k = |m: &HashMap<String, String>| m.keys().cloned().collect::<BTreeSet<_>>();
        let diff: Vec<_> = k(&en).symmetric_difference(&k(&de)).cloned().collect();
        assert!(diff.is_empty(), "keys differ: {diff:?}");
        for (key, v) in &en {
            for i in 0..4 {
                let p = format!("{{{i}}}");
                assert_eq!(v.contains(&p), de[key].contains(&p), "placeholder {p} in {key}");
            }
        }
    }

    /// Every string literal that looks like a key in the sources must exist.
    #[test]
    fn all_used_keys_exist() {
        let en = raw(EN);
        let prefixes: BTreeSet<&str> = en.keys().filter_map(|k| k.split_once('.')).map(|(p, _)| p).collect();
        let mut missing = BTreeSet::new();
        let mut dirs = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let source = std::fs::read_to_string(&p).unwrap();
                // Direct lookups also catch groups that do not exist at all.
                for call in ["t(\"", "tf(\""] {
                    for (i, _) in source.match_indices(call) {
                        let key = source[i + call.len()..].split('"').next().unwrap_or_default();
                        let word = source[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
                        if !word && key.contains('.') && !en.contains_key(key) {
                            missing.insert(key.to_owned());
                        }
                    }
                }
                for s in source.split('"') {
                    let shaped = s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._".contains(&b));
                    if let Some((pre, rest)) = s.split_once('.')
                        && shaped
                        && !rest.is_empty()
                        && !matches!(rest, "exe" | "dll" | "json" | "log")
                        && prefixes.contains(pre)
                        && !en.contains_key(s)
                    {
                        missing.insert(s.to_owned());
                    }
                }
            }
        }
        assert!(missing.is_empty(), "missing translations: {missing:?}");
    }
}
