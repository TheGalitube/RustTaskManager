//! CSV and JSON export of the current process list.
use super::model::{Proc, Snapshot};
use crate::platform::windows::filetime_to_unix;
use serde_json::{Value, json};

const HEADER: &str = "pid,parent_pid,name,description,publisher,user,session,status,cpu_percent,cpu_time_seconds,\
private_working_set_bytes,working_set_bytes,commit_bytes,io_bytes_per_second,disk_bytes_per_second,\
network_bytes_per_second,gpu_percent,gpu_dedicated_bytes,threads,handles,architecture,elevated,\
started_unix,path,command_line";

/// RFC 4180 quoting; also defuses spreadsheet formulas in attacker-controlled names.
fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_owned() };
    if s.contains(['"', ',', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(String::new, |v| v.to_string())
}

fn row(p: &Proc) -> String {
    let m = &p.meta;
    [
        p.key.pid.to_string(),
        p.parent.to_string(),
        csv_field(&p.name),
        csv_field(&m.description),
        csv_field(&m.publisher),
        csv_field(m.user.as_deref().unwrap_or("")),
        p.session.to_string(),
        format!("{:?}", p.status),
        format!("{:.2}", p.cpu),
        format!("{:.3}", p.cpu_time as f64 / 1e7),
        p.ws_private.to_string(),
        p.ws.to_string(),
        p.commit.to_string(),
        format!("{:.0}", p.io_rate),
        opt(p.disk_rate.map(|v| v.round())),
        opt(p.net_rate.map(|v| v.round())),
        opt(p.gpu),
        opt(p.gpu_dedicated),
        p.threads.to_string(),
        p.handles.to_string(),
        m.arch.label().to_owned(),
        opt(m.elevated),
        filetime_to_unix(p.key.create_time).max(0).to_string(),
        csv_field(m.path.as_deref().unwrap_or("")),
        csv_field(m.command_line.as_deref().unwrap_or("")),
    ]
    .join(",")
}

/// Missing values are empty fields, not zeros.
pub fn csv(s: &Snapshot) -> String {
    // The BOM makes Excel read the file as UTF-8.
    let mut out = String::from("\u{feff}");
    out.push_str(HEADER);
    out.push_str("\r\n");
    for p in s.procs.iter() {
        out.push_str(&row(p));
        out.push_str("\r\n");
    }
    out
}

/// Missing values are `null`.
pub fn json(s: &Snapshot) -> String {
    let procs: Vec<Value> = s
        .procs
        .iter()
        .map(|p| {
            json!({
                "pid": p.key.pid, "parent_pid": p.parent, "name": &*p.name,
                "description": p.meta.description, "publisher": p.meta.publisher,
                "user": p.meta.user.as_deref(), "session": p.session, "status": format!("{:?}", p.status),
                "cpu_percent": p.cpu, "cpu_time_seconds": p.cpu_time as f64 / 1e7,
                "private_working_set_bytes": p.ws_private, "working_set_bytes": p.ws,
                "commit_bytes": p.commit, "io_bytes_per_second": p.io_rate,
                "disk_bytes_per_second": p.disk_rate, "network_bytes_per_second": p.net_rate,
                "gpu_percent": p.gpu, "gpu_dedicated_bytes": p.gpu_dedicated,
                "threads": p.threads, "handles": p.handles, "architecture": p.meta.arch.label(),
                "elevated": p.meta.elevated, "started_unix": filetime_to_unix(p.key.create_time).max(0),
                "path": p.meta.path.as_deref(), "command_line": p.meta.command_line,
            })
        })
        .collect();
    let v = json!({
        "time_unix": filetime_to_unix(s.time),
        "cpu_percent": s.cpu.total,
        "cpu_mhz": s.cpu.mhz,
        "cores_percent": s.cpu.cores,
        "process_count": s.memory.status.processes,
        "thread_count": s.memory.status.threads,
        "handle_count": s.memory.status.handles,
        "memory": {
            "used_bytes": s.memory.used(), "total_bytes": s.memory.status.total,
            "available_bytes": s.memory.status.available, "committed_bytes": s.memory.status.committed,
            "cached_bytes": s.memory.cached(), "compressed_bytes": s.memory.compressed,
            "paged_pool_bytes": s.memory.status.paged_pool, "nonpaged_pool_bytes": s.memory.status.nonpaged_pool,
        },
        "disks": s.disks.iter().map(|d| json!({
            "index": d.info.index, "model": d.info.model, "active_percent": d.active,
            "read_bytes_per_second": d.read_rate, "write_bytes_per_second": d.write_rate,
            "response_ms": d.response_ms, "queue": d.queue, "temperature_celsius": d.temperature,
        })).collect::<Vec<_>>(),
        "networks": s.nets.iter().map(|n| json!({
            "name": n.info.name, "received_bytes_per_second": n.recv_rate, "sent_bytes_per_second": n.send_rate,
        })).collect::<Vec<_>>(),
        "gpus": s.gpus.iter().map(|g| json!({
            "name": g.info.name, "percent": g.utilization,
            "engines": g.engines.iter().map(|(n, v)| (n.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "dedicated_bytes": g.dedicated, "shared_bytes": g.shared, "temperature_celsius": g.temperature(),
        })).collect::<Vec<_>>(),
        "processes": procs,
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn snap() -> Snapshot {
        let p = Proc { name: "a,\"b\".exe".into(), ..Default::default() };
        Snapshot { procs: Arc::new(vec![p]), ..Default::default() }
    }

    #[test]
    fn csv_is_well_formed() {
        let c = csv(&snap());
        let mut l = c.lines();
        let columns = l.next().unwrap().split(',').count();
        let row = l.next().unwrap();
        assert!(row.contains("\"a,\"\"b\"\".exe\""));
        assert_eq!(row.replace("\"a,\"\"b\"\".exe\"", "x").split(',').count(), columns);
        assert_eq!(csv_field("=cmd()"), "'=cmd()");
    }

    #[test]
    fn json_marks_missing_values() {
        let v: Value = serde_json::from_str(&json(&snap())).unwrap();
        assert!(v["processes"][0]["network_bytes_per_second"].is_null());
    }
}
