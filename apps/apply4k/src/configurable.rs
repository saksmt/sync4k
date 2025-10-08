use thiserror::Error;

#[derive(Error, Debug, Clone, Copy, Eq, PartialEq)]
pub enum Error {
    ConfigurationError(),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Configuration error")
    }
}

pub trait Configurable {
    fn configure(&mut self, config: &serde_json::Value) -> Result<(), Error>;
}

impl <A: Configurable, B: Configurable> Configurable for (A, B) {
    fn configure(&mut self, config: &serde_json::Value) -> Result<(), Error> {
        self.0.configure(config)?;
        self.1.configure(config)?;

        Ok(())
    }
}

pub trait NoConfig {}
impl <A: NoConfig> Configurable for A {
    fn configure(&mut self, _config: &serde_json::Value) -> Result<(), Error> {
        Ok(())
    }
}

pub trait ImmutableConfigurable: Sized {
    fn with_configuration(&self, config: &serde_json::Value) -> Result<Self, Error>;
}
impl <A: Configurable + Sized + Clone> ImmutableConfigurable for A {
    fn with_configuration(&self, config: &serde_json::Value) -> Result<Self, Error> {
        let mut copy = self.clone();
        copy.configure(config)?;
        Ok(copy)
    }
}
