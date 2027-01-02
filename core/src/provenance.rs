// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-c1ce06ab38b524d5

//! Authorship and build provenance compiled into every RestZero binary.
//!
//! The readable constants are intentionally referenced by `--version` and
//! the dashboard, so they survive release stripping. `BUILD_ID` is computed
//! by `core/build.rs` from the compiled source tree (documentation excluded)
//! and matches the value checked by `scripts/verify-provenance.sh`.

/// Project author.
pub const AUTHOR: &str = "Aritra Naskar";
/// GitHub username of the author.
pub const GITHUB_USER: &str = "aritra2002";
/// GitHub profile URL.
pub const GITHUB_URL: &str = "https://github.com/aritra2002";
/// Source repository URL.
pub const REPOSITORY_URL: &str = "https://github.com/aritra2002/restzero";
/// SPDX license identifier.
pub const LICENSE_SPDX: &str = "AGPL-3.0-or-later";
/// License URL shown in version output.
pub const LICENSE_URL: &str = "https://www.gnu.org/licenses/agpl-3.0.html";
/// Copyright line.
pub const COPYRIGHT: &str = "Copyright (C) 2026 Aritra Naskar";
/// Release version of this build (from `Cargo.toml`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Display name of the application.
pub const APP_NAME: &str = "RestZero";
/// Version prefix of the deterministic source-tree build ID.
pub const BUILD_ID_PREFIX: &str = "dFX-build-v1:";
/// Per-file fingerprint algorithm version.
pub const PROVENANCE_VERSION: &str = "dFX-provenance-v1";

/// Build ID of the source tree this binary was compiled from, for example
/// `dFX-build-v1:0123…` (64 lowercase hex characters after the prefix).
pub const BUILD_ID: &str = env!("RESTZERO_BUILD_ID");

/// Multi-line version/attribution block printed by `--version`.
pub fn version(program: &str) -> String {
    format!(
        "{program} {VERSION}\n\
         {COPYRIGHT} <{GITHUB_URL}>\n\
         License: {LICENSE_SPDX} <{LICENSE_URL}>\n\
         Source: {REPOSITORY_URL}\n\
         Build: {BUILD_ID}"
    )
}

/// Compact one-line attribution shown in the dashboard footer.
pub fn credit() -> String {
    format!("github.com/{GITHUB_USER} · {LICENSE_SPDX}")
}

/// Compact tooltip text for the dashboard, using the GitHub handle only.
pub fn dashboard_version(program: &str) -> String {
    format!(
        "{program} {VERSION}\n\
         GitHub: github.com/{GITHUB_USER}\n\
         License: {LICENSE_SPDX} <{LICENSE_URL}>\n\
         Build: {BUILD_ID}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_identity_is_compiled_in() {
        assert_eq!(AUTHOR, "Aritra Naskar");
        assert_eq!(GITHUB_USER, "aritra2002");
        assert_eq!(GITHUB_URL, "https://github.com/aritra2002");
        assert_eq!(REPOSITORY_URL, "https://github.com/aritra2002/restzero");
        assert_eq!(LICENSE_SPDX, "AGPL-3.0-or-later");
        assert!(COPYRIGHT.contains(AUTHOR));
    }

    #[test]
    fn version_block_exposes_author_license_and_build_id() {
        let v = version(APP_NAME);
        assert!(v.starts_with(&format!("{APP_NAME} {VERSION}\n")));
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        assert!(v.contains("Aritra Naskar"));
        assert!(v.contains("https://github.com/aritra2002"));
        assert!(v.contains("AGPL-3.0-or-later"));
        assert!(v.contains("https://github.com/aritra2002/restzero"));
        assert!(v.contains(BUILD_ID));
        let credit = credit();
        assert!(!credit.contains(AUTHOR));
        assert!(credit.contains("github.com/aritra2002"));
        assert!(credit.contains("AGPL-3.0-or-later"));
        let tip = dashboard_version(APP_NAME);
        assert!(!tip.contains(AUTHOR));
        assert!(tip.contains("github.com/aritra2002"));
        assert!(tip.contains("AGPL-3.0-or-later"));
        assert!(tip.contains(BUILD_ID));
    }

    #[test]
    fn build_id_has_expected_format() {
        let hex = BUILD_ID
            .strip_prefix(BUILD_ID_PREFIX)
            .expect("build ID prefix");
        assert_eq!(hex.len(), 64);
        assert!(hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    }
}
