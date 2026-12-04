//! Keep explicit browser badge signals and recipe components bounded and distinct.
use serde_json::Value;
use sha2::{Digest, Sha256};

const MAX_COUNT: i64 = 1_000_000;

// The pinned GitHub recipe uses its "indirect" slot for the header's generic
// notification indicator, not group/channel messages. Keep that indicator as a
// direct fallback when the notification page's numeric counter is unavailable;
// never add it to an already numeric count. Only remote pinned scripts receive
// this adapter; personal recipes return from the loader before this boundary.
const GITHUB_BADGE_FALLBACK_JS: &str = r#"
Ferdium.setBadge = function(direct, indirect){
  var directCount = Ferdium.safeParseInt(direct);
  var indicator = Ferdium.safeParseInt(indirect);
  window.__pakeSetBadge(directCount > 0 ? directCount : (indicator > 0 ? 1 : 0), 0);
};
"#;

// Match the pinned bytes, including old cache entries. A recipe update or a
// modified cache must keep the compatibility loop until it is reviewed again.
const GITHUB_SCOPE: &str = r#"Ferdium.watchBadge(getMessages, {
  target: () => [
    document.querySelector('#AppHeader-notifications-button'),
    document.querySelector('[data-target="notification-indicator.badge"]'),
    document.querySelector('li[data-item-id="inbox"]'),
    document.querySelector('a.h6[href^="/notifications?query="]'),
  ],
  attributes: ['class', 'hidden', 'data-target', 'data-item-id', 'href'],
});"#;
const DISCORD_SCOPE: &str = r#"Ferdium.watchBadge(getMessages, {
  target: () => [
    document.querySelector('[data-list-id="guildsnav"]'),
    document.querySelector('head > title'),
  ],
  attributes: ['class'],
});"#;

pub(crate) fn pinned_recipe_script(recipe_id: &str, mut script: String) -> (String, bool) {
    let adapter: Option<(&[u8], &str)> = match recipe_id {
        "github" => Some((
            &[
                0xa5, 0x1e, 0x9c, 0x5b, 0x09, 0x62, 0x59, 0x2b, 0x60, 0x83, 0x07, 0x89, 0x2c, 0x47,
                0xc4, 0x50, 0xae, 0x1d, 0x9d, 0x40, 0x30, 0x35, 0x1c, 0x1d, 0xe3, 0x12, 0x68, 0x03,
                0x7d, 0x24, 0xfa, 0xf7,
            ],
            GITHUB_SCOPE,
        )),
        "discord" => Some((
            &[
                0xb1, 0xbe, 0xb0, 0x67, 0x9b, 0xbc, 0x1f, 0xea, 0x2f, 0xcc, 0xe1, 0x0c, 0x8d, 0x58,
                0x9a, 0xa8, 0x43, 0x29, 0x65, 0xd7, 0x4e, 0xbc, 0xf8, 0x66, 0x48, 0x01, 0xca, 0x21,
                0x22, 0xf0, 0x3b, 0x7a,
            ],
            DISCORD_SCOPE,
        )),
        _ => None,
    };
    let scoped = adapter.is_some_and(|(digest, scope)| {
        if &Sha256::digest(script.as_bytes())[..] != digest {
            return false;
        }
        script = script.replacen("Ferdium.loop(getMessages);", scope, 1);
        true
    });
    if recipe_id == "github" {
        script.insert_str(0, GITHUB_BADGE_FALLBACK_JS);
    }
    (script, scoped)
}

fn bounded(value: Option<&Value>) -> i64 {
    value
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, MAX_COUNT)
}

// A renderer can suppress a full reply only after native code accepts these
// bounded values. Store the acknowledgement with the document and poll epoch.
pub(crate) fn snapshot_key(snapshot: &Value) -> String {
    let string = |value: Option<i64>| value.map(|value| value.to_string()).unwrap_or_default();
    let components = snapshot.get("b").filter(|value| value.is_object());
    let app_badge = snapshot
        .get("a")
        .and_then(Value::as_u64)
        .map(|value| value.min(MAX_COUNT as u64) as i64);
    format!(
        "{},{},{},{}",
        bounded(snapshot.get("u")),
        string(components.map(|value| bounded(value.get("direct")))),
        string(components.map(|value| bounded(value.get("indirect")))),
        string(app_badge)
    )
}

pub(crate) fn unread(snapshot: &Value, include_indirect: bool) -> i64 {
    // A website's standard API is authoritative, even when it explicitly clears.
    // That API supplies one total, not a direct/indirect classification.
    if let Some(count) = snapshot.get("a").and_then(Value::as_u64) {
        return count.min(MAX_COUNT as u64) as i64;
    }
    let legacy = bounded(snapshot.get("u"));
    if let Some(components) = snapshot.get("b").filter(|value| value.is_object()) {
        let direct = bounded(components.get("direct"));
        let indirect = bounded(components.get("indirect"));
        // An old custom recipe may still write __pakeUnread directly. Honor its
        // newer total rather than retaining unrelated last bridge components.
        if (direct + indirect).min(MAX_COUNT) == legacy {
            return (direct + if include_indirect { indirect } else { 0 }).min(MAX_COUNT);
        }
    }
    legacy
}

pub(crate) fn requires_browser_identity(host: &str) -> bool {
    // Telegram Web A otherwise mistakes Tauridium for its own Tauri desktop app
    // and invokes an unrelated set_notifications_count native command. Its normal
    // browser branch uses navigator.setAppBadge, captured by our generic bridge.
    host == "web.telegram.org"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scoped_adapters_only_match_the_audited_pinned_bytes() {
        for (id, source) in [
            (
                "github",
                include_str!("../../tools/fixtures/badges/github.js"),
            ),
            (
                "discord",
                include_str!("../../tools/fixtures/badges/discord.js"),
            ),
        ] {
            let (scoped_script, scoped) = pinned_recipe_script(id, source.to_owned());
            assert!(scoped, "{id}");
            assert!(scoped_script.contains("Ferdium.watchBadge(getMessages,"));
            assert!(!scoped_script.contains("Ferdium.loop(getMessages);"));
            let (changed_script, scoped) = pinned_recipe_script(id, format!("{source}\n"));
            assert!(!scoped, "{id}");
            assert!(changed_script.contains("Ferdium.loop(getMessages);"));
        }
    }

    #[test]
    fn discord_read_mentions_do_not_retain_an_unrequested_channel_badge() {
        let unread_mentions = json!({"u": 4, "b": {"direct": 3, "indirect": 1}});
        let read_mentions = json!({"u": 1, "b": {"direct": 0, "indirect": 1}});
        assert_eq!(unread(&unread_mentions, false), 3);
        assert_eq!(unread(&read_mentions, false), 0);
        assert_eq!(unread(&read_mentions, true), 1);
        assert_eq!(
            unread(&json!({"u": 0, "b": {"direct": 0, "indirect": 0}}), true),
            0
        );
    }

    #[test]
    fn explicit_browser_clears_override_old_recipe_and_legacy_counts() {
        for include_indirect in [false, true] {
            for count in [17, 2, 0] {
                assert_eq!(
                    unread(
                        &json!({"a": count, "u": 99,
                    "b": {"direct": 90, "indirect": 9}}),
                        include_indirect
                    ),
                    count
                );
            }
        }
    }

    #[test]
    fn legacy_custom_recipe_counts_and_explicit_zero_remain_supported() {
        for count in [8, 2, 0] {
            assert_eq!(unread(&json!({"u": count}), false), count);
        }
        assert_eq!(
            unread(&json!({"u": 0, "b": {"direct": 9, "indirect": 1}}), true),
            0
        );
        assert_eq!(
            unread(&json!({"u": 7, "b": {"direct": 9, "indirect": 1}}), false),
            7
        );
    }

    #[test]
    fn hostile_or_malformed_snapshot_values_cannot_escape_native_limits() {
        for snapshot in [
            json!(null),
            json!({}),
            json!({"u": -9}),
            json!({"u": "99", "a": "999"}),
            json!({"a": -1}),
            json!({"u": 2.5, "b": {"direct": 9.5}}),
        ] {
            assert_eq!(unread(&snapshot, true), 0);
        }
        assert_eq!(unread(&json!({"a": u64::MAX}), false), MAX_COUNT);
        assert_eq!(unread(&json!({"u": i64::MAX}), false), MAX_COUNT);
        let huge = json!({"u": MAX_COUNT, "b": {"direct": i64::MAX, "indirect": i64::MAX}});
        assert_eq!(unread(&huge, true), MAX_COUNT);
        assert_eq!(unread(&huge, false), MAX_COUNT);
    }

    #[test]
    fn browser_identity_exception_is_limited_to_the_actual_hosted_telegram() {
        assert!(requires_browser_identity("web.telegram.org"));
        for host in [
            "telegram.org",
            "t.me",
            "web.telegram.org.example.com",
            "example.com",
            "github.com",
            "discord.com",
            "mail.proton.me",
            "",
        ] {
            assert!(!requires_browser_identity(host), "{host}");
        }
    }
}
