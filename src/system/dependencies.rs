use std::path::Path;
use crate::system::java;

#[derive(Debug, Clone)]
pub struct DependencyCheck {
    pub id: &'static str,
    pub name: &'static str,
    pub available: bool,
    pub detail: String,
    pub arch_pkg: &'static str,
    pub ubuntu_pkg: &'static str,
    pub fedora_pkg: &'static str,
}

fn library_exists(soname: &str) -> bool {
    let search_dirs = [
        "/usr/lib",
        "/usr/lib64",
        "/usr/lib/x86_64-linux-gnu",
        "/lib/x86_64-linux-gnu",
    ];
    search_dirs.iter().any(|dir| Path::new(dir).join(soname).exists())
}

pub fn check_all_dependencies() -> Vec<DependencyCheck> {
    let java_found = java::find_java_25();
    vec![
        DependencyCheck {
            id: "alsa",
            name: "ALSA Audio Library",
            available: library_exists("libasound.so.2"),
            detail: "libasound.so.2".into(),
            arch_pkg: "alsa-lib",
            ubuntu_pkg: "libasound2t64",
            fedora_pkg: "alsa-lib",
        },
        DependencyCheck {
            id: "systemd",
            name: "systemd / udev Libraries",
            available: library_exists("libudev.so.1"),
            detail: "libudev.so.1".into(),
            arch_pkg: "systemd-libs",
            ubuntu_pkg: "libudev1",
            fedora_pkg: "systemd-libs",
        },
        DependencyCheck {
            id: "vulkan",
            name: "Vulkan ICD Loader",
            available: library_exists("libvulkan.so.1"),
            detail: "libvulkan.so.1".into(),
            arch_pkg: "vulkan-icd-loader",
            ubuntu_pkg: "libvulkan1",
            fedora_pkg: "vulkan-loader",
        },
        DependencyCheck {
            id: "jdk25",
            name: "OpenJDK 25 Runtime",
            available: java_found.is_some(),
            detail: java_found
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Not detected".into()),
            arch_pkg: "jdk25-openjdk",
            ubuntu_pkg: "openjdk-25-jdk",
            fedora_pkg: "java-25-openjdk",
        },
    ]
}
