use std::sync::Arc;

use anyhow::{Result, bail};

use super::Shared;

pub struct Output;

impl Output {
    pub fn open(_shared: Arc<Shared>) -> Result<Self> {
        bail!("the app can't play sound on this system yet")
    }

    pub fn is_broken(&self) -> bool {
        false
    }
}
