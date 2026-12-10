//! Per-service permission to pause a WebView2 document.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const SETTINGS_KEY: &str = "serviceWebviewSuspension";
pub(crate) const MIN_IDLE_SECONDS: u32 = 30;
pub(crate) const MAX_IDLE_SECONDS: u32 = 3600;

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
use windows::diagnostics::Explanation;
#[cfg(not(windows))]
type Explanation = ();

#[tauri::command]
pub(crate) async fn get_service_lifecycle(
    app: tauri::AppHandle,
    service_id: String,
) -> Result<Explanation, String> {
    #[cfg(windows)]
    {
        windows::diagnostics::read(app, service_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (app, service_id);
        Err("Background lifecycle details require Windows and WebView2".into())
    }
}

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

// Require an enforced script policy on the actual document response. A meta
// tag, report-only header or absence of script elements is not sufficient.
#[cfg(any(windows, test))]
fn scriptless_response(response: &Value) -> bool {
    if response.get("mimeType").and_then(Value::as_str) != Some("text/html")
        || response.get("fromServiceWorker").and_then(Value::as_bool) == Some(true)
        || !response
            .get("status")
            .and_then(Value::as_f64)
            .is_some_and(|s| (200.0..300.0).contains(&s))
    {
        return false;
    }
    let Some(headers) = response.get("headers").and_then(Value::as_object) else {
        return false;
    };
    let mut policies = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"));
    let Some(policy) = policies.next().and_then(|(_, value)| value.as_str()) else {
        return false;
    };
    if policies.next().is_some() || !policy.is_ascii() || policy.contains([',', '\n', '\r']) {
        return false;
    }
    let mut script = false;
    for directive in policy.split(';') {
        let mut words = directive.split_ascii_whitespace();
        match words.next().map(str::to_ascii_lowercase).as_deref() {
            Some("script-src")
                if !script && words.next() == Some("'none'") && words.next().is_none() =>
            {
                script = true
            }
            Some("script-src" | "script-src-elem" | "script-src-attr") => return false,
            _ => {}
        }
    }
    script
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scriptless_proof_requires_an_enforced_unambiguous_http_policy() {
        let template = json!({"status":200,"mimeType":"text/html","headers":{
            "Content-Security-Policy":"default-src 'self'; script-src 'none'; object-src 'none'"
        }});
        assert!(scriptless_response(&template));
        for misleading in [
            "default-src 'none'",
            "script-src 'none' 'self'",
            "script-src 'none'; script-src-attr 'unsafe-inline'",
            "script-src 'none'; script-src-elem 'self'",
            "script-src 'none'; script-src 'self'",
            "script-src 'none', default-src 'self'",
        ] {
            let mut value = template.clone();
            value["headers"]["Content-Security-Policy"] = misleading.into();
            assert!(!scriptless_response(&value), "{misleading}");
        }
        let mut report_only = template.clone();
        report_only["headers"] = json!({"Content-Security-Policy-Report-Only":"script-src 'none'"});
        assert!(!scriptless_response(&report_only));
        let mut worker = template;
        worker["fromServiceWorker"] = true.into();
        assert!(!scriptless_response(&worker));
    }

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
