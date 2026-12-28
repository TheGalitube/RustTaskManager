//! Turns the flat process list into Task Manager's app/background/Windows groups.
use super::model::{Category, Proc, ProcKey};
use std::collections::HashMap;

/// Summed resource usage of a group.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Totals {
    pub cpu: f32,
    pub memory: u64,
    pub io: f64,
    pub disk: Option<f64>,
    pub net: Option<f64>,
    pub gpu: Option<f32>,
    pub gpu_dedicated: Option<u64>,
    pub gpu_shared: Option<u64>,
}

fn add<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

impl Totals {
    pub fn add(&mut self, p: &Proc) {
        self.cpu += p.cpu;
        self.memory += p.ws_private;
        self.io += p.io_rate;
        self.disk = add(self.disk, p.disk_rate);
        self.net = add(self.net, p.net_rate);
        self.gpu = add(self.gpu, p.gpu).map(|g| g.min(100.0));
        self.gpu_dedicated = add(self.gpu_dedicated, p.gpu_dedicated);
        self.gpu_shared = add(self.gpu_shared, p.gpu_shared);
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub category: Category,
    /// Index of the leading process in the input slice.
    pub leader: usize,
    /// All members including the leader, leader first.
    pub members: Vec<usize>,
    pub totals: Totals,
}

/// Helper processes that always belong to whoever started them.
const HELPERS: [&str; 5] =
    ["conhost.exe", "openconsole.exe", "msedgewebview2.exe", "crashpad_handler.exe", "crashhelper.exe"];

fn directory(p: &Proc) -> Option<&str> {
    p.meta.path.as_deref()?.rsplit_once('\\').map(|(d, _)| d)
}

/// Should `child` be listed below `parent`?
fn belongs(child: &Proc, parent: &Proc) -> bool {
    if parent.key.pid <= 4 {
        return false;
    }
    if child.name.eq_ignore_ascii_case(&parent.name) || HELPERS.iter().any(|h| child.name.eq_ignore_ascii_case(h)) {
        // Service hosts share a name but are unrelated.
        return !child.name.eq_ignore_ascii_case("svchost.exe");
    }
    // Files installed below the parent's folder are parts of the same program.
    match (directory(child), directory(parent)) {
        (Some(c), Some(p)) => {
            let (c, p) = (c.to_ascii_lowercase(), p.to_ascii_lowercase());
            let shared = p.get(1..).is_some_and(|r| r.starts_with(":\\windows"));
            !shared && c.starts_with(&p) && matches!(c.as_bytes().get(p.len()), None | Some(b'\\'))
        }
        _ => false,
    }
}

/// Index of the process that `i` is grouped under, following the parent chain.
fn root_of(procs: &[Proc], by_pid: &HashMap<u32, usize>, mut i: usize) -> usize {
    for _ in 0..32 {
        let p = &procs[i];
        let Some(&j) = by_pid.get(&p.parent) else { break };
        let parent = &procs[j];
        // A younger "parent" merely reuses the PID of the real one.
        if j == i || parent.key.create_time > p.key.create_time || !belongs(p, parent) {
            break;
        }
        // An app window started by another program stays an app of its own.
        if p.window.is_some() && !p.name.eq_ignore_ascii_case(&parent.name) {
            break;
        }
        i = j;
    }
    i
}

/// Groups all processes except the idle process.
pub fn group(procs: &[Proc]) -> Vec<Group> {
    let by_pid: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.key.pid, i)).collect();
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for (i, p) in procs.iter().enumerate() {
        if p.key.pid == 0 {
            continue;
        }
        let root = root_of(procs, &by_pid, i);
        let g = *index.entry(root).or_insert_with(|| {
            groups.push(Group {
                category: procs[root].category,
                leader: root,
                members: vec![root],
                totals: Totals::default(),
            });
            groups.len() - 1
        });
        let g = &mut groups[g];
        g.totals.add(p);
        if i != root {
            g.members.push(i);
        }
        // One visible window makes the whole group an app.
        if p.category == Category::App {
            g.category = Category::App;
        }
    }
    groups
}

/// Depth-first order of the parent/child tree: `(index, depth)`.
pub fn tree(procs: &[Proc], cmp: &dyn Fn(&Proc, &Proc) -> std::cmp::Ordering) -> Vec<(usize, usize)> {
    let by_pid: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.key.pid, i)).collect();
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, p) in procs.iter().enumerate() {
        let parent = by_pid
            .get(&p.parent)
            .copied()
            .filter(|&j| j != i && procs[j].key.pid != 0 && procs[j].key.create_time <= p.key.create_time);
        children.entry(parent).or_default().push(i);
    }
    for v in children.values_mut() {
        v.sort_by(|&a, &b| cmp(&procs[a], &procs[b]));
    }
    let mut out = Vec::with_capacity(procs.len());
    let mut seen = vec![false; procs.len()];
    let mut stack: Vec<(usize, usize)> = children.get(&None).into_iter().flatten().rev().map(|&i| (i, 0)).collect();
    while let Some((i, d)) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        out.push((i, d));
        stack.extend(children.get(&Some(i)).into_iter().flatten().rev().map(|&c| (c, d + 1)));
    }
    // Equal timestamps can form a cycle that no root reaches; never lose a process.
    out.extend(seen.iter().enumerate().filter(|(_, s)| !**s).map(|(i, _)| (i, 0)));
    out
}

/// Stable identity of a group across refreshes.
pub fn group_key(procs: &[Proc], g: &Group) -> ProcKey {
    procs[g.leader].key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::{Meta, Window};
    use std::sync::Arc;

    fn p(pid: u32, parent: u32, name: &str, dir: &str, win: bool) -> Proc {
        Proc {
            key: ProcKey { pid, create_time: i64::from(pid) },
            parent,
            name: name.into(),
            meta: Arc::new(Meta { path: Some(format!("{dir}\\{name}").into()), ..Default::default() }),
            window: win.then(|| Arc::new(Window::default())),
            category: if win { Category::App } else { Category::Background },
            cpu: 1.0,
            ws_private: 10,
            ..Default::default()
        }
    }

    #[test]
    fn browser_children_are_aggregated() {
        let v = [
            p(10, 1, "chrome.exe", "C:\\Chrome", true),
            p(11, 10, "chrome.exe", "C:\\Chrome", false),
            p(12, 11, "chrome.exe", "C:\\Chrome", false),
            p(13, 10, "helper.exe", "C:\\Chrome\\1.2", false),
            p(14, 10, "other.exe", "C:\\Other", false),
        ];
        let g = group(&v);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].category, g[0].members.len()), (Category::App, 4));
        assert_eq!((g[0].totals.cpu, g[0].totals.memory), (4.0, 40));
        assert_eq!(g[0].totals.net, None, "unknown stays unknown");
    }

    #[test]
    fn service_hosts_stay_separate() {
        let sys = "C:\\Windows\\System32";
        let v = [p(5, 1, "svchost.exe", sys, false), p(6, 5, "svchost.exe", sys, false), p(7, 5, "x.exe", sys, false)];
        assert_eq!(group(&v).len(), 3);
    }

    #[test]
    fn similar_folder_names_do_not_match() {
        let v = [p(5, 1, "a.exe", "C:\\App", false), p(6, 5, "b.exe", "C:\\App2", false)];
        assert_eq!(group(&v).len(), 2);
    }

    #[test]
    fn tree_lists_everything_once() {
        let v = [p(3, 2, "c", "x", false), p(2, 1, "b", "x", false), p(9, 1, "d", "x", false)];
        let t = tree(&v, &|a, b| a.key.pid.cmp(&b.key.pid));
        assert_eq!(t, [(1, 0), (0, 1), (2, 0)]);
        let mut a = p(3, 2, "c", "x", false);
        let mut b = p(2, 3, "b", "x", false);
        (a.key.create_time, b.key.create_time) = (1, 1);
        assert_eq!(tree(&[a, b], &|_, _| std::cmp::Ordering::Equal).len(), 2);
    }
}
