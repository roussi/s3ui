use std::{
    env, fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hyper::{HeaderMap, header, http::uri::Authority};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use s3ui::storage::{Connection, Credentials, S3};

#[derive(Clone)]
pub struct Settings {
    pub bind: SocketAddr,
    pub directory: Option<PathBuf>,
    host: Option<String>,
    password: Option<[u8; 32]>,
}

impl Settings {
    #[cfg(test)]
    pub(crate) fn fixture(directory: Option<PathBuf>) -> Self {
        Self {
            bind: "127.0.0.1:0".parse().unwrap(),
            directory,
            host: None,
            password: None,
        }
    }

    pub fn from_env() -> Result<Self> {
        let bind = env::var("S3UI_BIND")
            .unwrap_or_else(|_| "127.0.0.1:8080".into())
            .parse()
            .context("Invalid S3UI_BIND address.")?;
        let directory = env::var_os("S3UI_DATA_DIR")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let host = env::var("S3UI_HOST").ok().filter(|s| !s.is_empty());
        if let Some(host) = &host {
            let authority: Authority = host
                .parse()
                .context("S3UI_HOST should contain a hostname and optional port.")?;
            ensure!(
                !authority.as_str().contains('@'),
                "S3UI_HOST does not accept credentials."
            );
        }
        let password = match env::var_os("S3UI_PASSWORD_FILE") {
            Some(path) => Some(
                fs::read_to_string(path)?
                    .trim_end_matches(['\r', '\n'])
                    .to_owned(),
            ),
            None => env::var("S3UI_PASSWORD").ok(),
        }
        .filter(|password| !password.is_empty())
        .map(|password| Sha256::digest(password.as_bytes()).into());
        ensure!(
            host.is_none() || password.is_some(),
            "Set a password when configuring S3UI_HOST."
        );
        Ok(Self {
            bind,
            directory,
            host,
            password,
        })
    }

    pub fn accepts_host(&self, headers: &HeaderMap) -> bool {
        let Some(value) = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let Ok(authority) = value.parse::<Authority>() else {
            return false;
        };
        if let Some(host) = &self.host {
            return authority.as_str().eq_ignore_ascii_case(host);
        }
        matches!(
            authority.host().to_ascii_lowercase().as_str(),
            "localhost" | "127.0.0.1" | "[::1]"
        )
    }

    pub fn authenticates(&self, headers: &HeaderMap) -> bool {
        let Some(expected) = &self.password else {
            return true;
        };
        let Some(header) = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let Some((scheme, value)) = header.split_once(' ') else {
            return false;
        };
        if !scheme.eq_ignore_ascii_case("basic") {
            return false;
        }
        let Ok(decoded) = STANDARD.decode(value) else {
            return false;
        };
        let Some(password) = decoded.strip_prefix(b"s3ui:") else {
            return false;
        };
        bool::from(
            expected
                .as_slice()
                .ct_eq(Sha256::digest(password).as_slice()),
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    connection: Connection,
    credentials: Credentials,
}

#[derive(Clone)]
pub struct Profile {
    stored: Stored,
    pub client: Arc<S3>,
}

impl Profile {
    fn new(stored: Stored) -> Result<Self> {
        let client = Arc::new(S3::new_for_web(
            stored.connection.clone(),
            stored.credentials.clone(),
        )?);
        Ok(Self { stored, client })
    }

    pub fn from_credentials(connection: Connection, credentials: Credentials) -> Result<Self> {
        Self::new(Stored {
            connection,
            credentials,
        })
    }

    pub fn from_environment() -> Result<Option<Self>> {
        s3ui::storage::environment_connection()?
            .map(|(connection, credentials)| Self::from_credentials(connection, credentials))
            .transpose()
    }

    pub fn id(&self) -> &str {
        &self.stored.connection.id
    }

    pub fn connection(&self) -> &Connection {
        &self.stored.connection
    }
}

#[derive(Deserialize)]
pub struct ProfileForm {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub endpoint: String,
    pub region: String,
    #[serde(default)]
    pub bucket: String,
    pub access_key: String,
    pub secret: Option<String>,
    pub token: Option<String>,
    #[serde(default)]
    pub path_style: bool,
}

impl ProfileForm {
    pub fn build(self, old: Option<&Profile>) -> Result<Profile> {
        let name = self.name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 100,
            "Enter a connection name up to 100 characters."
        );
        let connection = Connection {
            id: old.map_or_else(|| Uuid::new_v4().to_string(), |old| old.id().to_owned()),
            credential_id: String::new(),
            name: name.into(),
            endpoint: self.endpoint.trim().into(),
            region: self.region.trim().into(),
            bucket: self.bucket.trim().into(),
            access_key: self.access_key.trim().into(),
            path_style: self.path_style,
        };
        let credentials = Credentials {
            secret: self
                .secret
                .filter(|secret| !secret.is_empty())
                .unwrap_or_else(|| {
                    old.map_or_else(String::new, |old| old.stored.credentials.secret.clone())
                }),
            token: self.token.unwrap_or_else(|| {
                old.map_or_else(String::new, |old| old.stored.credentials.token.clone())
            }),
        };
        Profile::new(Stored {
            connection,
            credentials,
        })
    }
}

pub fn load(directory: Option<&Path>) -> Result<Vec<Profile>> {
    let Some(directory) = directory else {
        return Ok(Vec::new());
    };
    fs::create_dir_all(directory).context("Could not create the S3UI data directory.")?;
    match fs::read(directory.join("connections.json")) {
        Ok(data) => serde_json::from_slice::<Vec<Stored>>(&data)?
            .into_iter()
            .filter(|stored| stored.connection.id != s3ui::storage::ENVIRONMENT_CONNECTION_ID)
            .map(Profile::new)
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).context("Could not read the S3UI connections file."),
    }
}

pub fn save(directory: Option<&Path>, profiles: &[Profile]) -> Result<()> {
    let Some(directory) = directory else {
        return Ok(());
    };
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    let connections: Vec<_> = profiles.iter().map(|profile| &profile.stored).collect();
    serde_json::to_writer(&mut file, &connections)?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(directory.join("connections.json"))
        .context("Could not save S3UI connections.")?;
    Ok(())
}
