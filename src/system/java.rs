use std::path::{Path, PathBuf};
use std::process::Command;

pub fn parse_java_major_version(output: &str) -> Option<u32> {
    let marker = output.find("version \"")?;
    let rest = &output[marker + 9..];
    let end = rest.find('"')?;
    let ver = &rest[..end];
    let first = ver.split('.').next()?;
    first.parse::<u32>().ok()
}

pub fn probe_java_major(java_bin: &Path) -> Option<u32> {
    let out = Command::new(java_bin).arg("-version").output().ok()?;
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    parse_java_major_version(&combined)
}

pub fn find_java_25() -> Option<PathBuf> {
    let candidates = [
        "/usr/lib/jvm/java-25-openjdk/bin/java",
        "/usr/lib/jvm/java-25-openjdk-amd64/bin/java",
        "/usr/lib/jvm/default/bin/java",
        "/usr/bin/java",
    ];
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if path.exists() && probe_java_major(&path) == Some(25) {
            return Some(path);
        }
    }
    None
}
