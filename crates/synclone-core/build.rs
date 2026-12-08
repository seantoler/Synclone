//! Bake Synclone's own Google OAuth client into the build when the builder
//! has one (D-030). The values come from the environment only, never from
//! a file in the repo:
//!
//! - `SYNCLONE_GOOGLE_CLIENT_ID`
//! - `SYNCLONE_GOOGLE_CLIENT_SECRET`
//!
//! Without both, Drive sign-in uses rclone's shared client, as before,
//! except in a distribution build (below), where Google Drive is then
//! unavailable.
//!
//! `SYNCLONE_DISTRIBUTION=1` (set by the release workflow) marks a build
//! for users: it ignores developer and test overrides from the environment
//! (D-036).
//! Values are trimmed (a pasted trailing space is common). Nothing is
//! printed: build script output is not shown unless cargo runs with -vv,
//! and even then only as `rustc-env` lines.

fn main() {
    let get = |k: &str| {
        println!("cargo:rerun-if-env-changed={k}");
        std::env::var(k)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    if get("SYNCLONE_DISTRIBUTION").is_some_and(|v| v != "0") {
        println!("cargo:rustc-env=SYNCLONE_BUILT_DISTRIBUTION=1");
    }
    // Which commit this build is from, for "status" and the retest kit's
    // report (D-049). GitHub sets GITHUB_SHA in every workflow run; a
    // developer build has none and says so by leaving it out (asking git
    // here would go stale: this script does not run again at each commit).
    if let Some(c) = get("GITHUB_SHA").filter(|c| c.len() >= 7 && c.chars().all(|ch| ch.is_ascii_hexdigit())) {
        println!("cargo:rustc-env=SYNCLONE_BUILT_COMMIT={}", &c[..c.len().min(12)]);
    }
    let id = get("SYNCLONE_GOOGLE_CLIENT_ID");
    let secret = get("SYNCLONE_GOOGLE_CLIENT_SECRET");
    match (id, secret) {
        (Some(id), Some(secret)) => {
            println!("cargo:rustc-env=SYNCLONE_BUILT_GOOGLE_CLIENT_ID={id}");
            println!("cargo:rustc-env=SYNCLONE_BUILT_GOOGLE_CLIENT_SECRET={secret}");
        }
        (None, None) => {}
        _ => println!(
            "cargo:warning=only one of SYNCLONE_GOOGLE_CLIENT_ID and SYNCLONE_GOOGLE_CLIENT_SECRET is set; using rclone's shared Google client"
        ),
    }
}
