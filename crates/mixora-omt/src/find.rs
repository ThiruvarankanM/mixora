use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::{Mutex, OnceLock, PoisonError},
    thread,
    time::{Duration, Instant},
};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo, instance_name_unescaped};

const SERVICE: &str = "_omt._tcp.local.";
const PREFIX: &str = "omt://";
/// The longest name the network's directory takes.
const LONGEST: usize = 63;
const PATIENCE: Duration = Duration::from_secs(3);

/// Full names and where they are.
type Found = BTreeMap<String, Vec<SocketAddr>>;

static FOUND: Mutex<Found> = Mutex::new(Found::new());

fn found() -> std::sync::MutexGuard<'static, Found> {
    FOUND.lock().unwrap_or_else(PoisonError::into_inner)
}

// One for the whole program. Asking the network starts with the first use.
fn daemon() -> Result<&'static ServiceDaemon, String> {
    static DAEMON: OnceLock<Result<ServiceDaemon, String>> = OnceLock::new();
    let daemon = DAEMON.get_or_init(|| ServiceDaemon::new().map_err(|e| e.to_string()));
    daemon.as_ref().map_err(Clone::clone)
}

fn browse() -> Result<(), String> {
    static SEARCH: OnceLock<Result<(), String>> = OnceLock::new();
    SEARCH
        .get_or_init(|| {
            let events = daemon()?.browse(SERVICE).map_err(|e| e.to_string())?;
            let note = move || {
                while let Ok(event) = events.recv() {
                    match event {
                        ServiceEvent::ServiceResolved(service) => {
                            let port = service.get_port();
                            let addresses = service.get_addresses().iter();
                            let addresses = addresses.map(mdns_sd::ScopedIp::to_ip_addr);
                            let name = instance_name_unescaped(service.get_fullname());
                            found().insert(name, in_order(addresses.collect(), port));
                        }
                        ServiceEvent::ServiceRemoved(_, name) => {
                            found().remove(&instance_name_unescaped(&name));
                        }
                        _ => {}
                    }
                }
            };
            let thread = thread::Builder::new().name("mixora-omt-find".into());
            thread.spawn(note).map(drop).map_err(|e| e.to_string())
        })
        .clone()
}

// The usual kind of address first. The others only work with the name of a network card.
fn in_order(mut addresses: Vec<IpAddr>, port: u16) -> Vec<SocketAddr> {
    addresses.retain(|ip| !matches!(ip, IpAddr::V6(ip) if ip.is_unicast_link_local()));
    addresses.sort_by_key(|ip| (ip.is_ipv6(), *ip));
    let places = addresses.into_iter().map(|ip| SocketAddr::new(ip, port));
    places.collect()
}

/// The full names of all sources seen on the network. The first call only starts the search.
pub fn sources() -> Result<Vec<String>, String> {
    browse()?;
    Ok(found().keys().cloned().collect())
}

/// Where an address like `omt://STUDIO (Camera 1)` or `omt://192.168.1.20:6400` leads.
/// Looks for a name for a few seconds.
pub fn locate(address: &str) -> Result<Vec<SocketAddr>, String> {
    let target = match address.split_at_checked(PREFIX.len()) {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case(PREFIX) => rest.trim(),
        _ => return Err(format!("the address must start with {PREFIX}")),
    };
    if !target.contains('(') {
        let places = target.trim_end_matches('/').to_socket_addrs();
        return places.map(Iterator::collect).map_err(|e| e.to_string());
    }
    browse()?;
    let start = Instant::now();
    loop {
        if let Some(places) = found().get(target).filter(|p| !p.is_empty()) {
            return Ok(places.clone());
        }
        if start.elapsed() > PATIENCE {
            return Err(format!("no source named {target} is on the network"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn computer() -> String {
    let name = gethostname::gethostname().to_string_lossy().to_uppercase();
    let name = name.trim_end_matches(".LOCAL");
    if name.is_empty() {
        "MIXORA".into()
    } else {
        name.into()
    }
}

// Both names are cut where they are too long together, but the source keeps half of the room.
fn full_name(computer: &str, source: &str) -> String {
    let source = source.trim().replace(['(', ')'], "");
    let room = LONGEST - " ()".len();
    let computer = cut(computer, room - source.len().min(room / 2));
    let source = cut(&source, room - computer.len());
    format!("{computer} ({source})")
}

fn cut(name: &str, longest: usize) -> &str {
    name[..name.floor_char_boundary(longest)].trim_end()
}

/// Shows a source to the network until dropped.
#[derive(Debug)]
pub(crate) struct Announcement {
    name: String,
}

impl Announcement {
    pub(crate) fn new(source: &str, port: u16) -> Result<Self, String> {
        let computer = computer();
        let host: String = computer
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let host = format!("{}.local.", cut(&host, LONGEST));
        let name = full_name(&computer, source);
        let none: Option<std::collections::HashMap<String, String>> = None;
        let service = ServiceInfo::new(SERVICE, &name, &host, "", port, none)
            .map_err(|e| e.to_string())?
            .enable_addr_auto();
        let name = service.get_fullname().to_owned();
        daemon()?.register(service).map_err(|e| e.to_string())?;
        Ok(Self { name })
    }
}

impl Drop for Announcement {
    fn drop(&mut self) {
        if let Ok(daemon) = daemon() {
            let _ = daemon.unregister(&self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{full_name, in_order, locate};

    #[test]
    fn long_names_are_cut() {
        assert_eq!(full_name("STUDIO", " Program "), "STUDIO (Program)");
        assert_eq!(full_name("STUDIO", "Cam (left)"), "STUDIO (Cam left)");
        let long = full_name("STUDIO", &"é".repeat(60));
        assert!(long.len() <= 63 && long.ends_with("é)"), "{long}");
        let long = full_name(&"S".repeat(70), "Program");
        assert_eq!(long, format!("{} (Program)", "S".repeat(53)));
        let long = full_name(&"S".repeat(70), &"é".repeat(60));
        assert_eq!(long, format!("{} ({})", "S".repeat(30), "é".repeat(15)));
    }

    #[test]
    fn addresses_with_a_port_need_no_search() {
        let places = locate("OMT://127.0.0.1:6400/").unwrap();
        assert_eq!(places, ["127.0.0.1:6400".parse().unwrap()]);
        assert!(locate("rtsp://127.0.0.1:6400").is_err());
        assert!(locate("omt://127.0.0.1").is_err());
        assert!(locate("é").is_err());
    }

    #[test]
    fn the_usual_addresses_come_first() {
        let addresses = ["fd00::1", "fe80::1", "10.0.0.2"].map(|a| a.parse().unwrap());
        let places = in_order(addresses.to_vec(), 6400);
        let expected = ["10.0.0.2:6400", "[fd00::1]:6400"].map(|a| a.parse().unwrap());
        assert_eq!(places, expected);
    }
}
