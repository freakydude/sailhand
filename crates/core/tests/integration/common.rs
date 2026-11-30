//! Helpers shared by the integration tests: the fake Moonraker in the same process.

use fake_moonraker::access::AccessConfig;
use fake_moonraker::machine::MachineProfile;
use fake_moonraker::server::{ServerConfig, serve};
use sailhand_core::Endpoint;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

/// How long a test waits for the service to reach an expected state.
pub const WAIT_LIMIT: Duration = Duration::from_secs(10);

/// A fake configuration that runs fast enough for tests.
pub fn fast_config() -> ServerConfig {
    ServerConfig { time_scale: 1000.0, status_interval: Duration::from_millis(20), ..ServerConfig::default() }
}

/// Serves the fake on a free local port and returns its address.
pub async fn serve_on_free_port(config: ServerConfig) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, config));
    address
}

/// A plain HTTP fake with the given machine and, if set, access control.
pub async fn start_fake(profile: MachineProfile, access: Option<AccessConfig>) -> Endpoint {
    let address = serve_on_free_port(ServerConfig { profile, access, ..fast_config() }).await;
    Endpoint::parse(&address.to_string()).unwrap()
}
