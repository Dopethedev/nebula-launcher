//! Language-ready strings. Not a full translation framework; UI strings are
//! keyed and resolved through `tr()`. `Profile::language` (`en` default) selects
//! language; English fallback. No hard-coded final strings scattered unkeyed.

pub const EN: &str = "en";

/// Resolve a UI string. `lang` e.g. "en". Falls back to English `key`.
pub fn tr(lang: &str, key: &str) -> &'static str {
    // English source; other languages can be added without touching call sites.
    let _ = lang;
    match key {
        // first-run
        "first_run.title" => "Welcome to Nebula",
        "first_run.subtitle" => "Minecraft: Java Edition 1.21.1. No account needed.",
        "first_run.username" => "Choose an offline username",
        "first_run.username_hint" => "3-16 letters, numbers, underscore",
        "first_run.signin" => "Sign in with Microsoft",
        "first_run.ram" => "Pick RAM",
        "first_run.ram_hint" => "Recommended: 4 GB. You can change it later.",
        "first_run.gamedir" => "Pick a game directory",
        "first_run.gamedir_hint" => {
            "Nebula keeps its own folder; your real Minecraft saves are untouched."
        }
        "first_run.install" => "Install Minecraft 1.21.1",
        "first_run.ready" => "You're ready to play",
        "first_run.start" => "Start playing",
        "first_run.finish" => "Finish",
        "first_run.next" => "Next",
        "first_run.back" => "Back",
        // settings
        "settings.reduce_motion" => "Reduce motion",
        "settings.opening_animation" => "Show opening animation on startup",
        "settings.ram" => "RAM",
        "settings.java_path" => "Java path override",
        "settings.game_dir" => "Game directory",
        "settings.language" => "Language",
        "settings.check_updates" => "Check for updates",
        "settings.checking_updates" => "Checking for updates…",
        "settings.open_logs" => "Open logs folder",
        "settings.reset" => "Reset launcher",
        // friends
        "friends.note" => {
            "Friends connects directly to other players and may use public relay servers. No accounts; no server run by Nebula."
        }
        "friends.disable" => "Enable Friends",
        _ => "",
    }
}

pub fn language(profile_language: &str) -> &str {
    if profile_language.trim().is_empty() {
        EN
    } else {
        profile_language.trim()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_keys_resolve_english() {
        assert_eq!(super::tr("en", "first_run.ready"), "You're ready to play");
        assert_eq!(super::tr("fr", "first_run.ready"), "You're ready to play");
    }
}
