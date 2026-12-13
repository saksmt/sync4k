use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
  #[error("Configuration error")]
  ConfigurationError(),
  #[error("Deserialization error: {0}")]
  DeserializationError(#[from] serde_json::Error),
}

pub trait Configurable {
  /// # Errors
  ///
  /// Returns an error when `config` is invalid for this plugin.
  fn configure(&mut self, config: &serde_json::Value) -> Result<(), Error>;
}

impl<A: Configurable, B: Configurable> Configurable for (A, B) {
  fn configure(&mut self, config: &serde_json::Value) -> Result<(), Error> {
    self.0.configure(config)?;
    self.1.configure(config)?;

    Ok(())
  }
}

pub trait NoConfig {}
impl<A: NoConfig> Configurable for A {
  fn configure(&mut self, _config: &serde_json::Value) -> Result<(), Error> {
    Ok(())
  }
}

pub trait ImmutableConfigurable: Sized {
  /// # Errors
  ///
  /// Returns an error when `config` is invalid for this plugin.
  fn with_configuration(&self, config: &serde_json::Value) -> Result<Self, Error>;
}
impl<A: Configurable + Sized + Clone> ImmutableConfigurable for A {
  fn with_configuration(&self, config: &serde_json::Value) -> Result<Self, Error> {
    let mut copy = self.clone();
    copy.configure(config)?;
    Ok(copy)
  }
}
