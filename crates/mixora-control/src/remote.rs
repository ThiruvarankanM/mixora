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

/// Desktop listener survives show changes. Each runtime owns one show's sockets.
pub struct Remote {
    listener: TcpListener,
    password: Option<String>,
    runtime: Runtime,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("listener", &self.listener)
            .finish_non_exhaustive()
    }
}

impl Remote {
    pub fn start(
        address: SocketAddr,
        password: Option<String>,
        controller: Controller,
    ) -> io::Result<Self> {
        validate_listener(address, password.as_deref())?;
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let runtime = serve(&listener, password.clone(), controller)?;
        Ok(Self {
            listener,
            password,
            runtime,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.listener.local_addr().expect("bound TCP listener")
    }

    /// Disconnect old WebSockets so clients reconnect with a fresh snapshot.
    pub fn switch_show(&mut self, controller: Controller) -> io::Result<()> {
        self.runtime = serve(&self.listener, self.password.clone(), controller)?;
        Ok(())
    }
}

fn serve(
    listener: &TcpListener,
    password: Option<String>,
    controller: Controller,
) -> io::Result<Runtime> {
    let runtime = Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let socket = {
        let _guard = runtime.enter();
        tokio::net::TcpListener::from_std(listener.try_clone()?)?
    };
    let app = crate::router(controller, password).map_err(io::Error::other)?;
    runtime.spawn(async move {
        if let Err(error) = axum::serve(socket, app).await {
            eprintln!("Remote stopped: {error}");
        }
    });
    Ok(runtime)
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
}
