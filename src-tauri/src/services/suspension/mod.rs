//! Per-service permission to pause a WebView2 document.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const SETTINGS_KEY: &str = "serviceWebviewSuspension";
pub(crate) const MIN_IDLE_SECONDS: u32 = 30;
pub(crate) const MAX_IDLE_SECONDS: u32 = 3600;

#[cfg(windows)]
pub(crate) mod windows;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Preference {
    pub(crate) recipe_id: String,
    pub(crate) origin: String,
    pub(crate) idle_seconds: u32,
}

impl Preference {
    pub(crate) fn validate(&self) -> Result<(), String> {
        crate::local_profile::validate_recipe_id(&self.recipe_id)?;
        let url =
            tauri::Url::parse(&self.origin).map_err(|_| "Suspension requires a web origin")?;
        if !matches!(url.scheme(), "http" | "https")
            || !crate::ipc_security::service_navigation_allowed(&url)
            || url.origin().ascii_serialization() != self.origin
        {
            return Err("Suspension requires a canonical HTTP(S) origin".into());
        }
        if !(MIN_IDLE_SECONDS..=MAX_IDLE_SECONDS).contains(&self.idle_seconds) {
            return Err("Suspension inactivity must be between 30 and 3600 seconds".into());
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn for_service(settings: &Value, id: &str) -> Option<Self> {
        let value = settings.get(SETTINGS_KEY)?.get(id)?;
        let policy: Self = Self::deserialize(value).ok()?;
        policy.validate().ok()?;
        Some(policy)
    }
}

pub(crate) fn validate_settings(value: Option<&Value>) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let entries = value
        .as_object()
        .ok_or("Service suspension settings must be an object")?;
    if entries.len() > 10_000 {
        return Err("Too many service suspension settings".into());
    }
    for (id, entry) in entries {
        crate::storage_security::validate_service_id(id)?;
        let preference =
            Preference::deserialize(entry).map_err(|_| "Invalid service suspension setting")?;
        preference.validate()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_idle_range_and_origin_without_storing_url_credentials_or_paths() {
        let good = json!({"fixture": {"recipeId": "custom-website", "origin": "https://example.test", "idleSeconds": 120}});
        assert!(validate_settings(Some(&good)).is_ok());
        for bad_origin in [
            "file:///tmp",
            "https://user:pass@example.test",
            "https://example.test/app",
            "http://ipc.localhost",
        ] {
            let mut bad = good.clone();
            bad["fixture"]["origin"] = bad_origin.into();
            assert!(validate_settings(Some(&bad)).is_err());
        }
        for bad in [0, 29, 3601] {
            let mut value = good.clone();
            value["fixture"]["idleSeconds"] = bad.into();
            assert!(validate_settings(Some(&value)).is_err());
        }
        assert!(validate_settings(None).is_ok());
    }
}
