use std::io;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;

use mixora_engine::Controller;
use tokio::runtime::{Builder, Runtime};

use crate::{Access, Desk, Operator};

pub fn validate_listener(address: SocketAddr, access: &Access) -> io::Result<()> {
    let blank = |password: &String| password.trim().is_empty();
    if access.password.as_ref().is_some_and(blank)
        || (!address.ip().is_loopback() && access.is_open())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "set a nonempty MIXORA_PASSWORD or --users for remote access",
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
    desk: Desk,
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
        access: Access,
        controller: Controller,
    ) -> io::Result<Self> {
        validate_listener(address, &access)?;
        if let Some(tcp) = tcp {
            validate_listener(tcp, &access)?;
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
        let desk = Desk::new(controller, access).map_err(io::Error::other)?;
        if let Some(tcp) = tcp {
            runtime.spawn(desk.clone().serve_tcp(tcp));
        }
        if let Some(compat) = compat {
            runtime.spawn(desk.clone().serve_compat(compat));
        }
        let app = desk.router();
        runtime.spawn(async move {
            if let Err(error) = axum::serve(socket, app).await {
                eprintln!("Remote stopped: {error}");
            }
        });
        Ok(Self {
            address,
            desk,
            _runtime: runtime,
        })
    }

    /// Looks for plugins in `folder`.
    #[must_use]
    pub fn plugins_in(mut self, folder: PathBuf) -> Self {
        self.desk = self.desk.plugins_in(folder);
        self
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Disconnect old sockets so clients reconnect with a fresh snapshot.
    pub fn switch_show(&mut self, controller: Controller) -> io::Result<()> {
        self.desk.switch_show(controller).map_err(io::Error::other)
    }

    /// Everyone who is connected now.
    pub fn operators(&self) -> Vec<Operator> {
        self.desk.operators()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_requires_a_nonblank_password() {
        let address = "0.0.0.0:8088".parse().unwrap();
        let with = |password: Option<&str>| Access {
            password: password.map(str::to_owned),
            users: Vec::new(),
        };
        for password in [None, Some(""), Some("  ")] {
            assert!(validate_listener(address, &with(password)).is_err());
        }
        assert!(validate_listener(address, &with(Some("secret"))).is_ok());
        assert!(validate_listener("[::1]:8088".parse().unwrap(), &with(None)).is_ok());
    }

    #[test]
    fn the_compatible_port_stays_on_this_computer() {
        assert!(validate_compat("0.0.0.0:8099".parse().unwrap()).is_err());
        assert!(validate_compat("127.0.0.1:8099".parse().unwrap()).is_ok());
    }
}
