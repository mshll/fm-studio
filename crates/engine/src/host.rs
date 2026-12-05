use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioHost {
    #[default]
    System,
    Asio,
}

impl AudioHost {
    pub fn name(self) -> &'static str {
        todo!()
    }

    pub fn available() -> Vec<AudioHost> {
        todo!()
    }
}
