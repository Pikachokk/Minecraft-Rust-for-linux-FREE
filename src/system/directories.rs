use directories::ProjectDirs;
use std::path::PathBuf;

/// Proper XDG Base Directory layout keeping binaries, prepared resources,
/// Minecraft assets, user worlds, downloads, logs, and config strictly separated.
pub struct HorizonDirs {
    pub root: PathBuf,
    pub releases: PathBuf,
    pub prepared: PathBuf,
    pub minecraft: PathBuf,
    pub instances: PathBuf,
    pub downloads: PathBuf,
    pub logs: PathBuf,
    pub config: PathBuf,
}

impl HorizonDirs {
    pub fn discover() -> Self {
        let proj = ProjectDirs::from("org", "horizon", "horizon-launcher")
            .expect("Cannot resolve XDG base directories");
        let root = proj.data_dir().to_path_buf();
        Self {
            releases: root.join("releases"),
            prepared: root.join("prepared"),
            minecraft: root.join("minecraft"),
            instances: root.join("instances"),
            downloads: root.join("downloads"),
            logs: root.join("logs"),
            config: root.join("config"),
            root,
        }
    }

    pub fn ensure_all(&self) -> std::io::Result<()> {
        for dir in [
            &self.releases,
            &self.prepared,
            &self.minecraft,
            &self.instances,
            &self.downloads,
            &self.logs,
            &self.config,
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn release_dir(&self, tag: &str) -> PathBuf {
        self.releases.join(tag)
    }

    pub fn prepared_dir(&self, tag: &str) -> PathBuf {
        self.prepared.join(tag)
    }

    pub fn default_instance_dir(&self) -> PathBuf {
        self.instances.join("default")
    }
}
