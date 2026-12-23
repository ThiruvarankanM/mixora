use std::io;
use std::net::{SocketAddr, TcpListener};

use mixora_engine::Controller;
use tokio::runtime::{Builder, Runtime};

pub fn validate_listener(address: SocketAddr, password: Option<&str>) -> io::Result<()> {
    if password.is_some_and(|s| s.trim().is_empty())
        || (!address.ip().is_loopback() && password.is_none())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "set a nonempty MIXORA_PASSWORD for remote access",
        ));
    }
    Ok(())
}

/// The vMix-compatible protocol has no password, so it is only for programs on this computer.
pub fn validate_compat(address: SocketAddr) -> io::Result<()> {
    if address.ip().is_loopback() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "the vMix-compatible port has no password; use a 127.0.0.1 address",
    ))
}

fn bind(address: SocketAddr) -> io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    Ok((listener, address))
}

/// A single listener and runtime serve every show, including on Windows.
pub struct Remote {
    address: SocketAddr,
    shows: tokio::sync::watch::Sender<crate::Api>,
    _runtime: Runtime,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Remote {
    pub fn start(
        address: SocketAddr,
        tcp: Option<SocketAddr>,
        compat: Option<SocketAddr>,
        password: Option<String>,
        controller: Controller,
    ) -> io::Result<Self> {
        validate_listener(address, password.as_deref())?;
        if let Some(tcp) = tcp {
            validate_listener(tcp, password.as_deref())?;
        }
        if let Some(compat) = compat {
            validate_compat(compat)?;
        }
        let (listener, address) = bind(address)?;
        let tcp = tcp.map(bind).transpose()?;
        let compat = compat.map(bind).transpose()?;
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (socket, tcp, compat) = {
            let _guard = runtime.enter();
            let listen = tokio::net::TcpListener::from_std;
            (
                listen(listener)?,
                tcp.map(|(l, _)| listen(l)).transpose()?,
                compat.map(|(l, _)| listen(l)).transpose()?,
            )
        };
        let api = crate::subscribe(controller).map_err(io::Error::other)?;
        let (shows, _) = tokio::sync::watch::channel(api);
        if let Some(tcp) = tcp {
            runtime.spawn(crate::tcp::serve(tcp, shows.clone(), password.clone()));
        }
        if let Some(compat) = compat {
            runtime.spawn(crate::compat::serve(compat, shows.clone()));
        }
        let app = crate::routes(shows.clone(), password);
        runtime.spawn(async move {
            if let Err(error) = axum::serve(socket, app).await {
                eprintln!("Remote stopped: {error}");
            }
        });
        Ok(Self {
            address,
            shows,
            _runtime: runtime,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Disconnect old sockets so clients reconnect with a fresh snapshot.
    pub fn switch_show(&mut self, controller: Controller) -> io::Result<()> {
        let api = crate::subscribe(controller).map_err(io::Error::other)?;
        self.shows.send_replace(api);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_requires_a_nonblank_password() {
        let address = "0.0.0.0:8088".parse().unwrap();
        for password in [None, Some(""), Some("  ")] {
            assert!(validate_listener(address, password).is_err());
        }
        assert!(validate_listener(address, Some("secret")).is_ok());
        assert!(validate_listener("[::1]:8088".parse().unwrap(), None).is_ok());
    }

    #[test]
    fn the_compatible_port_stays_on_this_computer() {
        assert!(validate_compat("0.0.0.0:8099".parse().unwrap()).is_err());
        assert!(validate_compat("127.0.0.1:8099".parse().unwrap()).is_ok());
    }
}
