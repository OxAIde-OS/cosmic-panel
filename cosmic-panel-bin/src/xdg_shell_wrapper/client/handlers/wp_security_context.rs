use std::{
    os::unix::net::{UnixListener, UnixStream},
    sync::{Arc, Mutex},
};

#[cfg(target_os = "linux")]
use std::os::{linux::net::SocketAddrExt, unix::net::SocketAddr};

use cctk::wayland_client::{
    Dispatch, Proxy, QueueHandle, delegate_dispatch,
    globals::{BindError, GlobalList},
};
use rand::distr::{Alphanumeric, SampleString};
use rustix::fd::AsFd;
use sctk::globals::GlobalData;

use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};

use crate::xdg_shell_wrapper::{shared_state::GlobalState, space::WrapperSpace};

#[derive(Debug, Clone)]
pub struct SecurityContextManager {
    pub manager: WpSecurityContextManagerV1,
}

/// Security Context data.
#[derive(Debug)]
pub struct SecurityContext {
    pub conn: Arc<Mutex<Option<(UnixStream, UnixListener)>>>,
}

impl Drop for SecurityContext {
    fn drop(&mut self) {
        let mut guard = self.conn.lock().unwrap();
        if let Some((stream, _)) = guard.take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl SecurityContextManager {
    /// Create new security context manager.
    pub fn new(
        globals: &GlobalList,
        queue_handle: &QueueHandle<GlobalState>,
    ) -> Result<Self, BindError> {
        let manager = globals.bind(queue_handle, 1..=1, GlobalData)?;
        Ok(Self { manager })
    }

    /// Create a new security context.
    pub fn create_listener<T: 'static + WrapperSpace>(
        &self,
        qh: &QueueHandle<GlobalState>,
    ) -> std::io::Result<WpSecurityContextV1> {
        // SP3/Redox: the path-socket variant below HANGS the panel at startup (it connects to its own
        // listener before the compositor can accept: Redox's udsd blocks in connect). Until that is
        // reworked (connect after the request is flushed, from another thread) refuse the listener:
        // the caller logs the error and starts the applet with the host WAYLAND_DISPLAY instead.
        // See old-tracker#12.
        #[cfg(not(target_os = "linux"))]
        {
            let _ = qh;
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "security contexts: no abstract sockets here (and the path socket variant hangs, see #12)",
            ));
        }
        // create a close fd that we can use to close the listener
        let (close_fd_ours, close_fd) = rustix::pipe::pipe()?;
        let s: String = Alphanumeric.sample_string(&mut rand::rng(), 50);
        // Abstract unix sockets are Linux-only: on other systems (Redox) bind a socket in the
        // runtime dir and unlink the name as soon as both ends exist.
        #[cfg(target_os = "linux")]
        let (listener, conn) = {
            let addr = SocketAddr::from_abstract_name(s)?;
            // this also listens on the socket
            let listener = UnixListener::bind_addr(&addr)?;
            let conn = UnixStream::connect_addr(&addr)?;
            (listener, conn)
        };
        #[cfg(not(target_os = "linux"))]
        let (listener, conn) = {
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let path = dir.join(format!("panel-security-{}.sock", &s[..20]));
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path)?;
            let conn = UnixStream::connect(&path);
            let _ = std::fs::remove_file(&path);
            (listener, conn?)
        };
        let wp_security_context: WpSecurityContextV1 = self.manager.create_listener(
            listener.as_fd(),
            close_fd.as_fd(),
            qh,
            SecurityContext { conn: Arc::new(Mutex::new(None)) },
        );
        // XXX make sure no one else can connect to the listener
        drop(close_fd_ours);

        // we need to store the connection somewhere
        {
            let data = wp_security_context.data::<SecurityContext>().unwrap();
            let mut guard = data.conn.lock().unwrap();
            *guard = Some((conn, listener));
        }

        Ok(wp_security_context)
    }
}

impl Dispatch<WpSecurityContextManagerV1, GlobalData, GlobalState> for WpSecurityContextManagerV1 {
    fn event(
        _state: &mut GlobalState,
        _proxy: &WpSecurityContextManagerV1,
        _event: <WpSecurityContextManagerV1 as cctk::wayland_client::Proxy>::Event,
        _data: &GlobalData,
        _conn: &cctk::wayland_client::Connection,
        _qhandle: &cctk::wayland_client::QueueHandle<GlobalState>,
    ) {
        // No events.
        unimplemented!()
    }
}

impl Dispatch<WpSecurityContextV1, SecurityContext, GlobalState> for WpSecurityContextManagerV1 {
    fn event(
        _state: &mut GlobalState,
        _proxy: &WpSecurityContextV1,
        _event: <WpSecurityContextV1 as cctk::wayland_client::Proxy>::Event,
        _data: &SecurityContext,
        _conn: &cctk::wayland_client::Connection,
        _qhandle: &cctk::wayland_client::QueueHandle<GlobalState>,
    ) {
        // No events.
        unimplemented!()
    }
}

delegate_dispatch!(GlobalState: [WpSecurityContextManagerV1: GlobalData] => WpSecurityContextManagerV1);
delegate_dispatch!( GlobalState: [WpSecurityContextV1: SecurityContext] => WpSecurityContextManagerV1);
