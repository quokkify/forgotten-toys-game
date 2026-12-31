//! Which tests to run for the files that have changed.

use std::collections::BTreeSet;

/// Files in the root that every crate depends on.
const SHARED: &[&str] = &["Cargo.lock", "Cargo.toml", "rust-toolchain.toml", "check"];

/// What to add to `cargo test` for `files`, whose paths start at the root: the crates among
/// `members` that they belong to. Empty if there is nothing to test.
pub fn tests<'a>(members: &[&str], files: impl IntoIterator<Item = &'a str>) -> String {
    let mut crates = BTreeSet::new();
    for file in files {
        if SHARED.contains(&file) {
            return "--workspace".to_owned();
        }
        let owner = match file.split('/').collect::<Vec<_>>()[..] {
            ["data", ..] => "content",
            // They are built into the game.
            ["art", "ui" | "fonts", _, ..] => "app",
            [folder, _, ..] => folder,
            _ => continue,
        };
        if members.contains(&owner) {
            crates.insert(owner);
        }
    }
    let arguments: Vec<_> = crates.iter().map(|name| format!("-p {name}")).collect();
    arguments.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMBERS: &[&str] = &["app", "content", "sim", "xtask"];

    #[test]
    fn only_what_is_changed_is_tested() {
        for (files, expected) in [
            (&["docs/progress.md", "README.md", "art/x.png"][..], ""),
            (
                &["sim/src/lib.rs", "app/src/game.rs", "sim/Cargo.toml"],
                "-p app -p sim",
            ),
            (&["data/maps/town.tmx"], "-p content"),
            (&["art/ui/bg_menu@4x.png"], "-p app"),
            (&["art/fonts/YesevaOne-Regular.ttf"], "-p app"),
            (&["simple/src/lib.rs"], ""),
            (&["Cargo.lock"], "--workspace"),
            (&["Cargo.toml", "sim/src/lib.rs"], "--workspace"),
            (&["rust-toolchain.toml"], "--workspace"),
            (&["check"], "--workspace"),
        ] {
            assert_eq!(tests(MEMBERS, files.iter().copied()), expected, "{files:?}");
        }
    }
}
