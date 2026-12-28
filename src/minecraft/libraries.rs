use crate::minecraft::version::{LibraryArtifact, LibraryEntry, LibraryRule};

/// Evaluates Mojang library allow/disallow rule ordering for target OS and arch.
pub fn rules_allow(rules: &[LibraryRule], os_name: &str, arch: &str) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        let os_matches = match &rule.os {
            None => true,
            Some(os) => {
                let name_ok = os.name.as_deref().map(|n| n == os_name).unwrap_or(true);
                let arch_ok = os
                    .arch
                    .as_deref()
                    .map(|a| (a == "x86_64" || a == "amd64") && arch == "x86_64" || a == arch)
                    .unwrap_or(true);
                name_ok && arch_ok
            }
        };
        if os_matches {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

/// Filters all required Linux x86_64 Maven libraries and native classifiers.
pub fn select_linux_x86_64_libraries(libraries: &[LibraryEntry]) -> Vec<LibraryArtifact> {
    let mut out = Vec::new();
    for lib in libraries {
        if !rules_allow(&lib.rules, "linux", "x86_64") {
            continue;
        }
        let Some(ref dls) = lib.downloads else {
            continue;
        };
        if let Some(ref artifact) = dls.artifact {
            out.push(artifact.clone());
        }
        if let Some(native) = dls.classifiers.get("natives-linux") {
            out.push(native.clone());
        }
    }
    out
}
