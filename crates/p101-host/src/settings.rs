use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use toml::{Table, Value};

static FILE: OnceLock<SettingsFile> = OnceLock::new();

pub struct SettingsFile(PathBuf);

impl SettingsFile {
    pub fn init(folder: &Path) {
        let _ = FILE.set(Self(folder.join("settings.toml")));
    }

    fn read(&self) -> io::Result<Table> {
        let bytes = match fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Table::new()),
            Err(error) => return Err(error),
        };
        Ok(toml::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!("invalid settings.toml: {error}");
            Table::new()
        }))
    }

    fn write(&self, key: &str, value: impl Serialize) -> io::Result<()> {
        let mut settings = self.read()?;
        let value = Value::try_from(value).map_err(io::Error::other)?;
        settings.insert(key.into(), value);
        fs::write(&self.0, settings.to_string())
    }
}

pub trait Setting {
    const KEY: &'static str;
    type Value: Serialize + DeserializeOwned;
    const DEFAULT: Self::Value;

    fn load() -> Self::Value {
        let saved = || FILE.get()?.read().ok()?.remove(Self::KEY)?.try_into().ok();
        saved().unwrap_or(Self::DEFAULT)
    }

    fn save(value: Self::Value) {
        if let Some(file) = FILE.get()
            && let Err(error) = file.write(Self::KEY, value)
        {
            tracing::warn!("settings.toml not saved: {error}");
        }
    }
}
