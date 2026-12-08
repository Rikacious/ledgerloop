//! Service configuration, read once at startup from environment variables.
//!
//! `RUST_LOG` is not read here: `tracing_subscriber::EnvFilter` reads it directly.

use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;

use crate::jobs::queue::Backoff;
use crate::jobs::worker::WorkerConfig;

const DEFAULT_BIND_ADDR: &str = "0.0.0.0:8080";
/// Default upload limit. 1M orders is about 90 MB of CSV; axum's own default is only 2 MB.
pub const DEFAULT_MAX_UPLOAD_MB: usize = 200;
pub const DEFAULT_JOB_MAX_ATTEMPTS: i32 = 3;

/// What this process runs (decision 19). One binary, one image; compose starts it as an
/// `api` container and `worker` containers. `all` (the default) is for local development.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Api,
    Worker,
    All,
}

impl Role {
    pub fn serves_http(self) -> bool {
        matches!(self, Self::Api | Self::All)
    }

    pub fn runs_jobs(self) -> bool {
        matches!(self, Self::Worker | Self::All)
    }
}

impl FromStr for Role {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "api" => Ok(Self::Api),
            "worker" => Ok(Self::Worker),
            "all" => Ok(Self::All),
            _ => Err(()),
        }
    }
}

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
    pub role: Role,
    pub job_max_attempts: i32,
    pub worker: WorkerConfig,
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

        let role = parse_or("ROLE", Role::All)?;
        let job_max_attempts = parse_or("JOB_MAX_ATTEMPTS", DEFAULT_JOB_MAX_ATTEMPTS)?;
        if job_max_attempts < 1 {
            return Err(invalid("JOB_MAX_ATTEMPTS"));
        }
        let defaults = WorkerConfig::default();
        let secs = |name, default: Duration| -> Result<Duration, ConfigError> {
            let s: u64 = parse_or(name, default.as_secs())?;
            if s == 0 {
                return Err(invalid(name));
            }
            Ok(Duration::from_secs(s))
        };
        let worker = WorkerConfig {
            lease: secs("JOB_LEASE_SECS", defaults.lease)?,
            heartbeat: secs("JOB_HEARTBEAT_SECS", defaults.heartbeat)?,
            poll: Duration::from_millis(parse_or("JOB_POLL_MS", defaults.poll.as_millis() as u64)?),
            backoff: Backoff {
                base: secs("JOB_BACKOFF_BASE_SECS", defaults.backoff.base)?,
                cap: secs("JOB_BACKOFF_CAP_SECS", defaults.backoff.cap)?,
                jitter: defaults.backoff.jitter,
            },
        };
        // A heartbeat must land well inside the lease, or a healthy job would be reclaimed.
        if worker.heartbeat * 2 > worker.lease {
            return Err(invalid("JOB_HEARTBEAT_SECS"));
        }

        Ok(Self {
            database_url,
            bind_addr,
            max_upload_bytes: max_upload_mb * 1024 * 1024,
            role,
            job_max_attempts,
            worker,
        })
    }
}

fn invalid(name: &'static str) -> ConfigError {
    ConfigError::Invalid {
        name,
        value: std::env::var(name).unwrap_or_default(),
    }
}

/// The variable parsed as `T`, or `default` when it isn't set.
fn parse_or<T: FromStr>(name: &'static str, default: T) -> Result<T, ConfigError> {
    match std::env::var(name) {
        Err(_) => Ok(default),
        Ok(raw) => raw
            .parse()
            .map_err(|_| ConfigError::Invalid { name, value: raw }),
    }
}
