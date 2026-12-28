use crate::app::{MainWindow, Theme};
use crate::settings::localization::Localizer;
use crate::settings::themes::ThemePalette;
use crate::system::dependencies::DependencyCheck;
use slint::ComponentHandle;

pub fn apply_theme(window: &MainWindow, palette: &ThemePalette) {
    let theme = window.global::<Theme>();
    theme.set_is_dark(palette.is_dark);
    theme.set_canvas(palette.canvas);
    theme.set_sidebar(palette.sidebar);
    theme.set_surface(palette.surface);
    theme.set_surface_subtle(palette.surface_subtle);
    theme.set_surface_hover(palette.surface_hover);
    theme.set_border(palette.border);
    theme.set_text_primary(palette.text_primary);
    theme.set_text_secondary(palette.text_secondary);
    theme.set_accent(palette.accent);
    theme.set_accent_hover(palette.accent_hover);
    theme.set_accent_soft(palette.accent_soft);
    theme.set_accent_fg(palette.accent_fg);
}

pub fn apply_strings(window: &MainWindow, loc: &Localizer) {
    let ru = loc.language.starts_with("ru");
    window.set_label_nav_home(loc.t("nav.home").into());
    window.set_label_nav_install(loc.t("nav.installation").into());
    window.set_label_nav_system(if ru { "Система" } else { "System" }.into());
    window.set_label_nav_profiles(loc.t("nav.profiles").into());
    window.set_label_nav_settings(if ru { "Настройки" } else { "Settings" }.into());

    let installed = window.get_is_installed();
    let play_label = if installed {
        if ru { "ИГРАТЬ" } else { "PLAY" }
    } else if ru {
        "УСТАНОВИТЬ"
    } else {
        "INSTALL"
    };
    window.set_label_play(play_label.into());
    window.set_label_fetch(if ru { "Проверить релизы" } else { "Fetch Releases" }.into());
    window.set_label_check_ready(if ru { "Проверить готовность" } else { "Check Ready" }.into());
    window.set_label_cancel(if ru { "Пауза / Отмена" } else { "Pause / Cancel" }.into());
    window.set_label_remove(if ru { "Удалить релиз" } else { "Remove Release" }.into());
    window.set_label_recheck(if ru { "Перепроверить" } else { "Re-check" }.into());
    window.set_label_save(if ru { "Сохранить" } else { "Save" }.into());
    window.set_label_open_dir(if ru { "Открыть папку" } else { "Open Folder" }.into());
    window.set_label_ok(if ru { "Установлен" } else { "Installed" }.into());
    window.set_label_missing(if ru { "Не найден" } else { "Missing" }.into());
    window.set_label_theme(if ru { "Тема оформления" } else { "Theme" }.into());
    window.set_label_accent(if ru { "Акцентный цвет" } else { "Accent Color" }.into());
    window.set_label_concurrency(if ru { "Параллельные загрузки" } else { "Download Concurrency" }.into());
    window.set_label_display(if ru { "Экран и запуск" } else { "Display & Launch" }.into());
    window.set_label_install_title(if ru { "Установка Horizon" } else { "Horizon Installation Pipeline" }.into());
    window.set_label_system_title(if ru { "Требования системы" } else { "System Requirements" }.into());
    window.set_label_profiles_title(if ru { "Профиль игрока" } else { "Player Profile" }.into());
    window.set_label_settings_title(if ru { "Оформление и настройки игры" } else { "Appearance & Game Settings" }.into());
    window.set_label_confirm_title(if ru { "Удалить установленный релиз?" } else { "Remove Installed Release?" }.into());
    window.set_label_confirm_desc(
        if ru {
            "Удаляет бинарники релиза Horizon и подготовленный кэш. Ваши миры, сохранения и настройки в instances/ останутся нетронутыми."
        } else {
            "Deletes the Horizon release binaries and prepared cache. Your worlds, saves, and settings in instances/ will remain intact."
        }
        .into(),
    );
    window.set_label_confirm_yes(if ru { "Удалить релиз" } else { "Remove Release" }.into());
    window.set_label_confirm_no(if ru { "Оставить" } else { "Keep It" }.into());
    window.set_label_sudo_note(
        if ru {
            "Запустите команду вручную в терминале — лаунчер никогда не вызывает sudo автоматически."
        } else {
            "Run manually in your terminal — the launcher never executes sudo automatically."
        }
        .into(),
    );
}

pub fn apply_dependencies(window: &MainWindow, deps: &[DependencyCheck], distro: &str, lang: &str) {
    window.set_current_distro(distro.into());
    let mut missing_arch = Vec::new();
    let mut missing_ubuntu = Vec::new();
    let mut missing_fedora = Vec::new();

    for dep in deps {
        match dep.id {
            "alsa" => {
                window.set_dep_alsa_ok(dep.available);
                window.set_dep_alsa_detail(dep.detail.clone().into());
            }
            "systemd" => {
                window.set_dep_systemd_ok(dep.available);
                window.set_dep_systemd_detail(dep.detail.clone().into());
            }
            "vulkan" => {
                window.set_dep_vulkan_ok(dep.available);
                window.set_dep_vulkan_detail(dep.detail.clone().into());
            }
            "jdk25" => {
                window.set_dep_java_ok(dep.available);
                window.set_dep_java_detail(dep.detail.clone().into());
            }
            _ => {}
        }
        if !dep.available {
            missing_arch.push(dep.arch_pkg);
            missing_ubuntu.push(dep.ubuntu_pkg);
            missing_fedora.push(dep.fedora_pkg);
        }
    }

    let all_ok_msg = if lang.starts_with("ru") {
        "Все обязательные библиотеки уже установлены!"
    } else {
        "All required libraries are already installed!"
    };

    let cmd = match distro {
        "ubuntu" => {
            if missing_ubuntu.is_empty() {
                all_ok_msg.to_string()
            } else {
                format!("sudo apt install {}", missing_ubuntu.join(" "))
            }
        }
        "fedora" => {
            if missing_fedora.is_empty() {
                all_ok_msg.to_string()
            } else {
                format!("sudo dnf install {}", missing_fedora.join(" "))
            }
        }
        _ => {
            if missing_arch.is_empty() {
                all_ok_msg.to_string()
            } else {
                format!("sudo pacman -Syu --needed {}", missing_arch.join(" "))
            }
        }
    };
    window.set_install_cmd(cmd.into());
}
