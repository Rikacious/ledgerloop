//! Service configuration, read once at startup from environment variables.
//!
//! `RUST_LOG` is not read here: `tracing_subscriber::EnvFilter` reads it directly.

use std::net::SocketAddr;

const DEFAULT_BIND_ADDR: &str = "0.0.0.0:8080";
/// Default upload limit. 1M orders is about 90 MB of CSV; axum's own default is only 2 MB.
pub const DEFAULT_MAX_UPLOAD_MB: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable {0}")]
    Missing(&'static str),
    #[error("invalid value for {name}: {value:?}")]
    Invalid { name: &'static str, value: String },
}

/// Deliberately not `Debug`: `database_url` contains the database password and
/// must never end up in logs.
pub struct Config {
    pub database_url: String,
    pub bind_addr: SocketAddr,
    pub max_upload_bytes: usize,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let database_url =
            std::env::var("DATABASE_URL").map_err(|_| ConfigError::Missing("DATABASE_URL"))?;

        let bind_raw = std::env::var("BIND_ADDR").unwrap_or_else(|_| DEFAULT_BIND_ADDR.to_owned());
        let bind_addr = bind_raw.parse().map_err(|_| ConfigError::Invalid {
            name: "BIND_ADDR",
            value: bind_raw.clone(),
        })?;

        let max_upload_mb = match std::env::var("MAX_UPLOAD_MB") {
            Err(_) => DEFAULT_MAX_UPLOAD_MB,
            Ok(raw) => {
                raw.parse::<usize>()
                    .ok()
                    .filter(|&mb| mb > 0)
                    .ok_or(ConfigError::Invalid {
                        name: "MAX_UPLOAD_MB",
                        value: raw,
                    })?
            }
        };

        Ok(Self {
            database_url,
            bind_addr,
            max_upload_bytes: max_upload_mb * 1024 * 1024,
        })
    }
}
