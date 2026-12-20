//! Targets without a backend (macOS is not a published Tarve target): every call says so.

use crate::pipeline::{Request, Shared};
use crate::{DeviceInfo, Error, Opened, Permission};
use std::sync::Arc;

pub const NAME: &str = "unsupported";

fn unsupported() -> Error {
    Error::new(
        "unsupported",
        "Audio capture is available on Windows, Linux and Android only",
    )
}

pub fn devices() -> Result<Vec<DeviceInfo>, Error> {
    Err(unsupported())
}

pub fn open(_request: &Request, _shared: Arc<Shared>) -> Result<Opened, Error> {
    Err(unsupported())
}

pub fn watch(_on: bool) -> Result<(), Error> {
    Err(unsupported())
}

pub fn permission() -> Permission {
    Permission::Unknown
}
