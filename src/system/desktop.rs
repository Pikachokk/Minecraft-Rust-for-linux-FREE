use anyhow::Result;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
const EMBEDDED_ICON: &[u8] = include_bytes!("../../ui/assets/app_emblem.jpg");

/// Escapes an executable path per the XDG Desktop Entry Exec quoting rules.
pub fn escape_exec_path(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len() + 2);
    escaped.push('"');
    for ch in path.chars() {
        if matches!(ch, '\\' | '"' | '`' | '$') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.push('"');
    escaped
}

#[cfg(target_os = "linux")]
fn xdg_data_home() -> Option<PathBuf> {
    if let Ok(val) = std::env::var("XDG_DATA_HOME") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".local/share"))
}

/// Automatically installs or updates `~/.local/share/applications/horizon-launcher.desktop`
/// and its icon so Horizon Launcher appears immediately in Linux app menus (Rofi/Wofi/KDE/GNOME).
pub fn ensure_desktop_entry() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let Some(data_home) = xdg_data_home() else {
            return Ok(());
        };
        let exe_path = std::env::current_exe()?;
        let exe_str = exe_path.to_string_lossy();

        let icons_dir = data_home.join("icons/hicolor/256x256/apps");
        std::fs::create_dir_all(&icons_dir)?;
        let icon_path = icons_dir.join("horizon-launcher.jpg");
        if std::fs::read(&icon_path).ok().as_deref() != Some(EMBEDDED_ICON) {
            std::fs::write(&icon_path, EMBEDDED_ICON)?;
        }

        let apps_dir = data_home.join("applications");
        std::fs::create_dir_all(&apps_dir)?;
        let desktop_path = apps_dir.join("horizon-launcher.desktop");

        let exec_cmd = escape_exec_path(&exe_str);
        let icon_str = icon_path.to_string_lossy();
        let contents = format!(
            "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Horizon Launcher\nGenericName=Minecraft Launcher\nComment=Launch the Rust Horizon Minecraft client\nExec={exec_cmd}\nIcon={icon_str}\nTerminal=false\nCategories=Game;\nStartupNotify=true\nStartupWMClass=horizon-launcher\n"
        );

        let needs_write = std::fs::read_to_string(&desktop_path)
            .map(|existing| existing != contents)
            .unwrap_or(true);

        if needs_write {
            std::fs::write(&desktop_path, &contents)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&desktop_path) {
                    let mut perms = meta.permissions();
                    perms.set_mode(0o644);
                    let _ = std::fs::set_permissions(&desktop_path, perms);
                }
            }
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&apps_dir)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            tracing::info!(path = %desktop_path.display(), "Registered .desktop menu entry");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::escape_exec_path;

    #[test]
    fn quotes_spaces_and_parentheses() {
        let p = "/home/user/Downloads/horizon-launcher (копия)/target/release/horizon-launcher";
        assert_eq!(
            escape_exec_path(p),
            "\"/home/user/Downloads/horizon-launcher (копия)/target/release/horizon-launcher\""
        );
    }
}
