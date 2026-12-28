//! Wait Chain Traversal: shows what the threads of a hung process are waiting for.
use super::{Result, WinError, check};
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub pid: u32,
    pub tid: u32,
    pub blocked: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Chain {
    pub nodes: Vec<Node>,
    pub deadlock: bool,
}

fn threads(pid: u32) -> Result<Vec<u32>> {
    unsafe {
        let snap = super::Handle::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut out = Vec::new();
        let mut ok = Thread32First(snap.raw(), &mut e);
        while ok != 0 {
            if e.th32OwnerProcessID == pid {
                out.push(e.th32ThreadID);
            }
            ok = Thread32Next(snap.raw(), &mut e);
        }
        Ok(out)
    }
}

/// Chains of all threads in `pid` that wait on another thread.
pub fn analyze(pid: u32) -> Result<Vec<Chain>> {
    unsafe {
        let session = OpenThreadWaitChainSession(0, None);
        if session.is_null() {
            return Err(WinError::last());
        }
        let result = threads(pid).and_then(|tids| {
            let mut chains = Vec::new();
            let mut last = Ok(());
            for tid in tids {
                let mut nodes: [WAITCHAIN_NODE_INFO; WCT_MAX_NODE_COUNT as usize] = std::mem::zeroed();
                let (mut n, mut cycle) = (nodes.len() as u32, 0);
                let r = check(GetThreadWaitChain(
                    session,
                    0,
                    WCT_OUT_OF_PROC_FLAG | WCT_OUT_OF_PROC_CS_FLAG | WCT_OUT_OF_PROC_COM_FLAG,
                    tid,
                    &mut n,
                    nodes.as_mut_ptr(),
                    &mut cycle,
                ));
                if r.is_err() {
                    last = r;
                    continue;
                }
                let list: Vec<Node> = nodes[..(n as usize).min(nodes.len())]
                    .iter()
                    .filter(|n| n.ObjectType == WctThreadType)
                    .map(|n| Node {
                        pid: n.Anonymous.ThreadObject.ProcessId,
                        tid: n.Anonymous.ThreadObject.ThreadId,
                        blocked: n.ObjectStatus == WctStatusBlocked,
                    })
                    .collect();
                if list.len() > 1 || cycle != 0 {
                    chains.push(Chain { nodes: list, deadlock: cycle != 0 });
                }
            }
            if chains.is_empty() { last.map(|()| chains) } else { Ok(chains) }
        });
        CloseThreadWaitChainSession(session);
        result
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn healthy_process_analyzes_without_crash() {
        let _ = super::analyze(std::process::id());
    }
}
