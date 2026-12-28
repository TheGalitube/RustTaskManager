//! Network adapters and their traffic counters.
use super::{AlignedBuf, Result, check_code, from_pwstr, registry::*};
use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::*;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LinkKind {
    #[default]
    Ethernet,
    Wifi,
    Vpn,
    Virtual,
    Cellular,
    Bluetooth,
}

impl LinkKind {
    /// Translation key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Ethernet => "net.ethernet",
            Self::Wifi => "net.wifi",
            Self::Vpn => "net.vpn",
            Self::Virtual => "net.virtual",
            Self::Cellular => "net.cellular",
            Self::Bluetooth => "net.bluetooth",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Adapter {
    pub luid: u64,
    /// Connection name, e.g. "Ethernet 2".
    pub name: String,
    pub description: String,
    pub manufacturer: Option<String>,
    pub kind: LinkKind,
    pub mac: Option<String>,
    pub ipv4: Vec<Ipv4Addr>,
    pub ipv6: Vec<Ipv6Addr>,
    pub dns_suffix: String,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct IfCounters {
    pub received: u64,
    pub sent: u64,
    pub link_bps: u64,
    pub up: bool,
}

/// Connected adapters, without loopback and filter pseudo-interfaces.
pub fn adapters() -> Vec<Adapter> {
    let mut buf = AlignedBuf::with_bytes(32 * 1024);
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut out = Vec::new();
    unsafe {
        for _ in 0..3 {
            let mut size = buf.len() as u32;
            let r = GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, std::ptr::null(), buf.as_mut_ptr(), &mut size);
            if r == windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW {
                buf.ensure(size as usize);
                continue;
            }
            if r != 0 {
                return out;
            }
            break;
        }
        let drivers = driver_vendors();
        let mut p = buf.as_ptr::<IP_ADAPTER_ADDRESSES_LH>();
        while !p.is_null() {
            let a = &*p;
            p = a.Next;
            if a.IfType == IF_TYPE_SOFTWARE_LOOPBACK || a.OperStatus != IfOperStatusUp {
                continue;
            }
            let guid = std::ffi::CStr::from_ptr(a.AdapterName.cast()).to_string_lossy().into_owned();
            let description = from_pwstr(a.Description);
            let mac = &a.PhysicalAddress[..a.PhysicalAddressLength as usize];
            let mut ad = Adapter {
                luid: a.Luid.Value,
                name: from_pwstr(a.FriendlyName),
                manufacturer: drivers.iter().find(|(g, _)| g.eq_ignore_ascii_case(&guid)).map(|(_, v)| v.clone()),
                kind: classify(a.IfType, a.TunnelType, &description),
                mac: (!mac.is_empty()).then(|| mac.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-")),
                description,
                dns_suffix: from_pwstr(a.DnsSuffix),
                ..Default::default()
            };
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                let sa = (*u).Address.lpSockaddr;
                match (*sa).sa_family {
                    AF_INET => {
                        let v = (*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                        ad.ipv4.push(Ipv4Addr::from(u32::from_be(v)));
                    }
                    AF_INET6 => ad.ipv6.push(Ipv6Addr::from((*sa.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte)),
                    _ => {}
                }
                u = (*u).Next;
            }
            out.push(ad);
        }
    }
    out
}

fn classify(if_type: u32, tunnel: i32, desc: &str) -> LinkKind {
    let d = desc.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| d.contains(w));
    if has(&["bluetooth"]) {
        LinkKind::Bluetooth
    } else if has(&["vpn", "wireguard", "wintun", "tap-", "nordlynx", "openvpn", "tailscale", "zerotier"])
        || if_type == IF_TYPE_PPP
        || tunnel != 0
    {
        LinkKind::Vpn
    } else if has(&["virtual", "hyper-v", "vmware", "vethernet"]) {
        LinkKind::Virtual
    } else if if_type == IF_TYPE_IEEE80211 {
        LinkKind::Wifi
    } else if if_type == IF_TYPE_WWANPP || if_type == IF_TYPE_WWANPP2 {
        LinkKind::Cellular
    } else {
        LinkKind::Ethernet
    }
}

/// `(adapter GUID, driver provider)` pairs from the network device class key.
fn driver_vendors() -> Vec<(String, String)> {
    const CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e972-e325-11ce-bfc1-08002be10318}";
    let Ok(k) = Key::open(Hive::LocalMachine, CLASS) else { return Vec::new() };
    k.subkeys()
        .iter()
        .filter_map(|s| {
            let k = Key::open(Hive::LocalMachine, &format!("{CLASS}\\{s}")).ok()?;
            Some((k.string("NetCfgInstanceId")?, k.string("ProviderName")?))
        })
        .collect()
}

pub fn counters(luid: u64) -> Result<IfCounters> {
    unsafe {
        let mut r: MIB_IF_ROW2 = std::mem::zeroed();
        r.InterfaceLuid.Value = luid;
        check_code(GetIfEntry2(&mut r))?;
        Ok(IfCounters {
            received: r.InOctets,
            sent: r.OutOctets,
            link_bps: r.TransmitLinkSpeed.max(r.ReceiveLinkSpeed),
            up: r.OperStatus == IfOperStatusUp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_readable() {
        for a in adapters() {
            assert!(!a.name.is_empty());
            assert!(counters(a.luid).unwrap().up);
        }
    }

    #[test]
    fn classification() {
        assert_eq!(classify(6, 0, "Realtek Gaming 2.5GbE"), LinkKind::Ethernet);
        assert_eq!(classify(71, 0, "Intel Wi-Fi 6E"), LinkKind::Wifi);
        assert_eq!(classify(53, 0, "NordLynx Tunnel"), LinkKind::Vpn);
        assert_eq!(classify(6, 0, "Hyper-V Virtual Ethernet Adapter"), LinkKind::Virtual);
    }
}
