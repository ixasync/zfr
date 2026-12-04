use std::path::PathBuf;

pub struct Tool {
    pub category: String,
    pub action: String,
    /// Workspace-relative entry for the current platform.
    pub entrypoint: Option<PathBuf>,
}

impl Tool {
    pub fn id(&self) -> String {
        format!("{}/{}", self.category, self.action)
    }

    pub fn command(&self) -> String {
        format!("{}-{}", self.category, self.action)
    }
}
