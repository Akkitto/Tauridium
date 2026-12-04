//! Presets and effective limits for recurring service work.
use serde_json::{Map, Value};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PerformanceMode {
    Feature,
    #[default]
    Balanced,
    Performance,
}

impl PerformanceMode {
    pub(crate) fn parse(value: Option<&Value>) -> Option<Self> {
        match value?.as_str()? {
            "feature" => Some(Self::Feature),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    pub(crate) fn from_settings(settings: &Value) -> Self {
        Self::parse(settings.get("performanceMode")).unwrap_or_default()
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Feature => "feature",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub(crate) const fn default_poll_seconds(self) -> u64 {
        match self {
            Self::Feature => 2,
            Self::Balanced => 4,
            Self::Performance => 0,
        }
    }

    pub(crate) fn poll_interval(settings: &Value) -> Option<Duration> {
        let mode = Self::from_settings(settings);
        if mode == Self::Performance {
            return None;
        }
        let seconds = settings
            .get("serviceNotificationIntervalSeconds")
            .and_then(Value::as_u64)
            .unwrap_or(mode.default_poll_seconds());
        (seconds > 0).then(|| Duration::from_secs(seconds.clamp(2, 60)))
    }

    #[cfg(any(windows, test))]
    pub(crate) fn adaptive_webview_lifecycle(settings: &Value) -> bool {
        Self::from_settings(settings) == Self::Performance
            || settings
                .get("adaptiveWebviewLifecycle")
                .and_then(Value::as_bool)
                == Some(true)
    }

    pub(crate) fn allows_icon_discovery(settings: &Value) -> bool {
        Self::from_settings(settings) != Self::Performance
            && settings
                .get("fetchMissingServiceIcons")
                .and_then(Value::as_bool)
                .unwrap_or(true)
    }

    pub(crate) fn apply_preset(self, changes: &mut Map<String, Value>) {
        changes.insert("preloadServices".into(), (self == Self::Feature).into());
        changes.insert("adaptiveWebviewLifecycle".into(), false.into());
        changes.insert(
            "serviceNotificationIntervalSeconds".into(),
            self.default_poll_seconds().into(),
        );
        changes.insert(
            "fetchMissingServiceIcons".into(),
            (self != Self::Performance).into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lifecycle_requires_performance_or_an_explicit_fine_tuning_override() {
        for preset in ["feature", "balanced"] {
            assert!(!PerformanceMode::adaptive_webview_lifecycle(
                &json!({"performanceMode": preset})
            ));
            assert!(PerformanceMode::adaptive_webview_lifecycle(&json!({
                "performanceMode": preset, "adaptiveWebviewLifecycle": true,
            })));
        }
        assert!(PerformanceMode::adaptive_webview_lifecycle(&json!({
            "performanceMode": "performance", "adaptiveWebviewLifecycle": false,
        })));
        assert!(!PerformanceMode::adaptive_webview_lifecycle(&json!({})));
    }

    #[test]
    fn icon_discovery_is_independent_of_cached_icon_reads() {
        assert!(PerformanceMode::allows_icon_discovery(&json!({})));
        assert!(!PerformanceMode::allows_icon_discovery(&json!({
            "performanceMode": "feature", "fetchMissingServiceIcons": false
        })));
        assert!(!PerformanceMode::allows_icon_discovery(&json!({
            "performanceMode": "performance", "fetchMissingServiceIcons": true
        })));
    }

    #[test]
    fn presets_select_the_expected_work_and_performance_enforces_its_polling_limit() {
        for (mode, preloads, seconds, icons) in [
            (PerformanceMode::Feature, true, 2, true),
            (PerformanceMode::Balanced, false, 4, true),
            (PerformanceMode::Performance, false, 0, false),
        ] {
            let mut patch = Map::new();
            mode.apply_preset(&mut patch);
            assert_eq!(patch["preloadServices"], preloads);
            assert_eq!(patch["serviceNotificationIntervalSeconds"], seconds);
            assert_eq!(patch["fetchMissingServiceIcons"], icons);
        }
        assert_eq!(
            PerformanceMode::poll_interval(&json!({
                "performanceMode": "performance", "serviceNotificationIntervalSeconds": 2
            })),
            None
        );
        assert_eq!(
            PerformanceMode::poll_interval(&json!({
                "performanceMode": "feature", "serviceNotificationIntervalSeconds": 0
            })),
            None
        );
        assert_eq!(
            PerformanceMode::poll_interval(&json!({
                "performanceMode": "balanced", "serviceNotificationIntervalSeconds": 15
            })),
            Some(Duration::from_secs(15))
        );
    }
}
