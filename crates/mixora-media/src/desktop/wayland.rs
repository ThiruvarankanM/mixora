use std::os::fd::OwnedFd;

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
    StartCastOptions,
};
use ashpd::desktop::{ResponseError, Session};

use crate::DesktopTarget;

/// A screen or window that the user picked in the system's own dialog.
#[derive(Debug)]
pub(crate) struct Portal {
    session: Session<Screencast>,
    pub remote: OwnedFd,
    pub node: u32,
}

impl Portal {
    /// Waits for the user to choose.
    pub fn open(target: &DesktopTarget) -> Result<Self, String> {
        let kind = match target {
            DesktopTarget::Screen(_) => SourceType::MONITOR,
            DesktopTarget::Window(_) => SourceType::WINDOW,
        };
        pollster::block_on(ask(kind)).map_err(|error| match error {
            ashpd::Error::Response(ResponseError::Cancelled) => "nothing was chosen".into(),
            error => error.to_string(),
        })
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        let _ = pollster::block_on(self.session.close());
    }
}

#[expect(clippy::default_trait_access, reason = "ashpd keeps the type private")]
async fn ask(kind: SourceType) -> ashpd::Result<Portal> {
    let portal = Screencast::new().await?;
    let session = portal.create_session(Default::default()).await?;
    match choose(&portal, &session, kind).await {
        Ok((remote, node)) => Ok(Portal {
            session,
            remote,
            node,
        }),
        Err(error) => {
            let _ = session.close().await;
            Err(error)
        }
    }
}

async fn choose(
    portal: &Screencast,
    session: &Session<Screencast>,
    kind: SourceType,
) -> ashpd::Result<(OwnedFd, u32)> {
    let options = SelectSourcesOptions::default()
        .set_sources(kind)
        .set_cursor_mode(CursorMode::EMBEDDED);
    portal.select_sources(session, options).await?.response()?;
    let chosen = portal
        .start(session, None, StartCastOptions::default())
        .await?;
    let chosen = chosen.response()?;
    let stream = chosen.streams().first().ok_or(ashpd::Error::NoResponse)?;
    let remote = portal
        .open_pipe_wire_remote(session, OpenPipeWireRemoteOptions::default())
        .await?;
    Ok((remote, stream.pipe_wire_node_id()))
}
