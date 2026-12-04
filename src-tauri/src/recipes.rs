use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

use crate::local_profile::validate_recipe_id;
use crate::write_atomic;

const CUSTOM_RECIPE_DIR: &str = "recipes";
const PACKAGE_FILE: &str = "package.json";
const WEBVIEW_FILE: &str = "webview.js";
const ICON_FILE: &str = "icon.svg";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecipeDraft {
    pub id: String,
    pub name: String,
    pub service_url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub has_custom_url: bool,
    #[serde(default)]
    pub has_team_id: bool,
    #[serde(default)]
    pub icon_svg: String,
    #[serde(default)]
    pub webview_js: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecipeStorageInfo {
    pub config_dir: String,
    pub recipes_dir: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomRecipeBackup {
    pub id: String,
    pub package: Value,
    #[serde(default)]
    pub icon_svg: String,
    #[serde(default)]
    pub webview_js: String,
}

fn generic_icon(label: &str) -> String {
    let text = label.chars().next().unwrap_or('T');
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#252936"/><text x="32" y="41" text-anchor="middle" font-family="system-ui,sans-serif" font-size="31" font-weight="700" fill="#fff">{text}</text></svg>"##
    )
}

fn bundled_icon_svg(recipe_id: &str, label: &str) -> String {
    match recipe_id {
        "arli-ai" => include_str!("../bundled-recipes/arli-ai/icon.svg").to_string(),
        "porkbun" => include_str!("../bundled-recipes/porkbun/icon.svg").to_string(),
        "deluxhost" => include_str!("../bundled-recipes/deluxhost/icon.svg").to_string(),
        _ => generic_icon(label),
    }
}

fn bundled_recipes() -> Vec<(&'static str, &'static str, &'static str, bool, &'static str)> {
    vec![
        (
            "custom-website",
            "Custom Website",
            "https://example.com",
            true,
            "Open any HTTP(S) website with a per-service URL.",
        ),
        (
            "nanogpt",
            "NanoGPT",
            "https://nano-gpt.com/chat",
            false,
            "NanoGPT browser chat.",
        ),
        (
            "arli-ai",
            "Arli AI",
            "https://www.arliai.com/account?lang=en",
            false,
            "Arli AI account and inference dashboard.",
        ),
        (
            "porkbun",
            "Porkbun",
            "https://porkbun.com/",
            false,
            "Porkbun domain management and account portal.",
        ),
        (
            "deluxhost",
            "DeluxHost",
            "https://dash.deluxhost.net/en/dashboard",
            false,
            "DeluxHost customer dashboard.",
        ),
        (
            "chutes",
            "Chutes",
            "https://chutes.ai/chat",
            false,
            "Chutes browser chat.",
        ),
        (
            "opencode",
            "OpenCode",
            "https://opencode.ai/go",
            true,
            "OpenCode browser client with optional workspace-specific routing.",
        ),
        (
            "woodpecker",
            "Woodpecker",
            "http://localhost:8000/",
            true,
            "Woodpecker CI web UI. Set Custom URL to the user-facing URL of your Woodpecker server.",
        ),
        (
            "codeberg",
            "Codeberg",
            "https://codeberg.org/",
            false,
            "Codeberg software collaboration. A website workspace ID can open a user or organization namespace directly.",
        ),
        (
            "sourcehut",
            "SourceHut",
            "https://sr.ht/",
            false,
            "SourceHut software forge. A website workspace ID can open a ~user namespace directly.",
        ),
        (
            "fritzbox",
            "Fritz!Box",
            "http://192.168.178.1/",
            true,
            "Fritz!Box router administration. Custom URL supports routers using another local address.",
        ),
        (
            "artifacts-mmo",
            "Artifacts MMO",
            "https://artifactsmmo.com/",
            false,
            "Artifacts MMO web experience for the programming MMORPG.",
        ),
        (
            "lumo",
            "Lumo",
            "https://lumo.proton.me/",
            false,
            "Proton Lumo AI web app.",
        ),
        (
            "suno",
            "Suno",
            "https://suno.com/create",
            false,
            "Suno AI music creation web app.",
        ),
        (
            "midjourney",
            "Midjourney",
            "https://www.midjourney.com/imagine",
            false,
            "Midjourney Create web app.",
        ),
        (
            "sora",
            "Sora",
            "https://sora.chatgpt.com/sunset",
            false,
            "OpenAI Sora legacy content export. The Sora web/app product was discontinued in April 2026.",
        ),
        (
            "grafana",
            "Grafana",
            "http://localhost:3000/",
            true,
            "Grafana web UI. Set Custom URL to your Grafana instance.",
        ),
        (
            "graylog",
            "Graylog",
            "http://localhost:9000/",
            true,
            "Graylog web interface. Set Custom URL to your Graylog instance.",
        ),
        (
            "kibana",
            "Kibana",
            "http://localhost:5601/",
            true,
            "Kibana web interface. Set Custom URL to your Kibana instance.",
        ),
        (
            "anytype",
            "Anytype",
            "https://anytype.io/",
            false,
            "Anytype website.",
        ),
        (
            "tauridium-google-ai-studio",
            "Google AI Studio",
            "https://aistudio.google.com/",
            false,
            "Google AI playground for testing Gemini models and building prompts.",
        ),
        (
            "tauridium-paperclip",
            "Paperclip",
            "http://localhost:3100/",
            true,
            "Paperclip AI agent management. Set Custom URL to your Paperclip instance.",
        ),
        (
            "tauridium-libertai",
            "LibertAI",
            "https://chat.libertai.io/",
            false,
            "LibertAI browser chat.",
        ),
        (
            "tauridium-adobe-express",
            "Adobe Express",
            "https://new.express.adobe.com/",
            false,
            "Adobe Express browser editor for graphics, documents, and videos.",
        ),
        (
            "tauridium-infomaniak-manager",
            "Infomaniak Manager",
            "https://manager.infomaniak.com/",
            false,
            "Infomaniak administration dashboard for hosting, domains, and billing.",
        ),
        (
            "tauridium-kroki",
            "Kroki",
            "https://kroki.io/#try",
            true,
            "Kroki browser playground for diagrams. Set Custom URL to use another Kroki web interface.",
        ),
        (
            "tauridium-foundry-vtt",
            "Foundry Virtual Tabletop",
            "http://localhost:30000/",
            true,
            "Foundry VTT game interface. Set Custom URL to your game server.",
        ),
        (
            "tauridium-whento",
            "WhenTo",
            "https://whento.be/",
            true,
            "WhenTo collaborative availability calendars. Set Custom URL to use a self-hosted instance.",
        ),
        (
            "tauridium-dnd-beyond",
            "D&D Beyond",
            "https://www.dndbeyond.com/",
            false,
            "D&D Beyond character sheets, campaigns, and rules.",
        ),
    ]
}

fn bundled_team_url(recipe_id: &str) -> Option<&'static str> {
    match recipe_id {
        "opencode" => Some("https://opencode.ai/workspace/{teamId}/go"),
        "codeberg" => Some("https://codeberg.org/{teamId}"),
        "sourcehut" => Some("https://sr.ht/~{teamId}/"),
        _ => None,
    }
}

pub(crate) fn is_bundled_recipe(recipe_id: &str) -> bool {
    bundled_recipes().iter().any(|recipe| recipe.0 == recipe_id)
}

fn bundled_recipe(recipe_id: &str) -> Option<Value> {
    bundled_recipes()
        .into_iter()
        .find(|recipe| recipe.0 == recipe_id)
        .map(|(id, name, service_url, has_custom_url, description)| {
            let team_url = bundled_team_url(id);
            json!({
                "id": id,
                "name": name,
                "description": description,
                "version": "1.0.0",
                "config": {
                    "serviceURL": service_url,
                    "teamURL": team_url,
                    "hasCustomUrl": has_custom_url,
                    "hasTeamId": team_url.is_some()
                }
            })
        })
}

fn svg_data_uri(svg: &str) -> String {
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg.as_bytes())
    )
}

fn preview_from_package(id: &str, package: &Value, source: &str, icon: Option<String>) -> Value {
    let name = package
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id);
    let description = package
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut preview = json!({
        "id": id,
        "name": name,
        "description": description,
        "source": source
    });
    if let Some(icon) = icon {
        preview["icons"] = json!({ "svg": icon });
    }
    preview
}

fn bundled_previews() -> Vec<Value> {
    bundled_recipes()
        .into_iter()
        .filter_map(|(id, name, _url, _custom, _description)| {
            let package = bundled_recipe(id)?;
            Some(preview_from_package(
                id,
                &package,
                "bundled",
                Some(svg_data_uri(&bundled_icon_svg(id, name))),
            ))
        })
        .collect()
}

pub(crate) fn custom_recipes_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let root = app
        .path()
        .app_config_dir()
        .map(|dir| dir.join(CUSTOM_RECIPE_DIR))
        .map_err(|error| format!("Custom recipe configuration directory unavailable: {error}"))?;
    recover_interrupted_recipe_restore(&root)?;
    Ok(root)
}

pub(crate) fn backup_custom_recipes(app: &AppHandle) -> Result<Vec<CustomRecipeBackup>, String> {
    backup_custom_recipes_from(&custom_recipes_dir(app)?)
}

fn backup_custom_recipes_from(root: &Path) -> Result<Vec<CustomRecipeBackup>, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Unable to read custom recipe directory: {error}")),
    };
    let mut backups = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("Unable to read custom recipe entry: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Unable to inspect custom recipe entry: {error}"))?;
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let package_path = entry.path().join(PACKAGE_FILE);
        // package.json is written last when a custom recipe is committed. Windows
        // also has legacy revision caches here, which have no discovery marker.
        if !backup_recipe_file_present(&package_path)? {
            continue;
        }
        let id = entry
            .file_name()
            .to_str()
            .ok_or_else(|| "Custom recipe folder name is not valid UTF-8".to_string())?
            .to_ascii_lowercase();
        validate_recipe_id(&id)?;
        if is_bundled_recipe(&id) {
            return Err(format!(
                "Custom recipe folder uses a reserved Tauridium id: {id}"
            ));
        }
        let mut package = read_package(&package_path)?;
        package["id"] = Value::String(id.clone());
        let icon_svg = read_optional_backup_recipe_file(&entry.path().join(ICON_FILE))?;
        let webview_js = read_optional_backup_recipe_file(&entry.path().join(WEBVIEW_FILE))?;
        backups.push(CustomRecipeBackup {
            id,
            package,
            icon_svg,
            webview_js,
        });
    }
    backups.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(backups)
}

fn backup_recipe_file_present(path: &Path) -> Result<bool, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Unable to inspect recipe {}: {error}",
                path.display()
            ))
        }
    };
    let linked = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        linked || metadata.file_attributes() & 0x400 != 0
    };
    if !metadata.is_file() || linked {
        return Err(format!(
            "Recipe backup requires a regular, unlinked file: {}",
            path.display()
        ));
    }
    Ok(true)
}

fn read_optional_backup_recipe_file(path: &Path) -> Result<String, String> {
    if !backup_recipe_file_present(path)? {
        return Ok(String::new());
    }
    fs::read_to_string(path)
        .map_err(|error| format!("Unable to read recipe {}: {error}", path.display()))
}

fn prepared_backup_recipes(
    backups: &[CustomRecipeBackup],
) -> Result<Vec<(String, Value, String, String)>, String> {
    let mut prepared = Vec::with_capacity(backups.len());
    let mut seen = BTreeMap::<String, ()>::new();
    for backup in backups {
        let id = backup.id.trim().to_ascii_lowercase();
        validate_recipe_id(&id)?;
        if seen.insert(id.clone(), ()).is_some() {
            return Err(format!("Backup contains duplicate custom recipe id: {id}"));
        }
        if is_bundled_recipe(&id) {
            return Err(format!("Backup recipe id is reserved by Tauridium: {id}"));
        }
        let mut package = backup.package.clone();
        validate_package(&package)?;
        package["id"] = Value::String(id.clone());
        prepared.push((
            id,
            package,
            backup.icon_svg.clone(),
            backup.webview_js.clone(),
        ));
    }
    Ok(prepared)
}

pub(crate) fn validate_custom_recipe_backups(backups: &[CustomRecipeBackup]) -> Result<(), String> {
    prepared_backup_recipes(backups).map(|_| ())
}

pub(crate) fn merge_custom_recipe_backups(
    current: &[CustomRecipeBackup],
    incoming: &[CustomRecipeBackup],
) -> Result<Vec<CustomRecipeBackup>, String> {
    validate_custom_recipe_backups(current)?;
    validate_custom_recipe_backups(incoming)?;
    let mut merged = BTreeMap::<String, CustomRecipeBackup>::new();
    for backup in current.iter().chain(incoming.iter()) {
        merged.insert(backup.id.trim().to_ascii_lowercase(), backup.clone());
    }
    Ok(merged.into_values().collect())
}

fn recipe_swap_paths(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let parent = root
        .parent()
        .ok_or_else(|| "Custom recipe directory has no parent".to_string())?;
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Custom recipe directory name is invalid".to_string())?;
    Ok((
        parent.join(format!(".{name}.restore-tmp")),
        parent.join(format!(".{name}.restore-bak")),
    ))
}

fn recover_interrupted_recipe_restore(root: &Path) -> Result<(), String> {
    let (staging, rollback) = recipe_swap_paths(root)?;
    if !root.exists() && rollback.exists() {
        fs::rename(&rollback, root)
            .map_err(|error| format!("Unable to recover interrupted recipe restore: {error}"))?;
    }
    if root.exists() && staging.exists() {
        fs::remove_dir_all(&staging).map_err(|error| {
            format!("Unable to clear interrupted recipe restore staging: {error}")
        })?;
    }
    if root.exists() && rollback.exists() {
        fs::remove_dir_all(&rollback)
            .map_err(|error| format!("Unable to clear completed recipe restore backup: {error}"))?;
    }
    Ok(())
}

pub(crate) fn replace_custom_recipes_exact(
    app: &AppHandle,
    backups: &[CustomRecipeBackup],
) -> Result<usize, String> {
    let prepared = prepared_backup_recipes(backups)?;
    let root = custom_recipes_dir(app)?;
    let parent = root
        .parent()
        .ok_or_else(|| "Custom recipe directory has no parent".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Unable to create recipe configuration directory: {error}"))?;
    let (staging, rollback) = recipe_swap_paths(&root)?;

    if staging.exists() {
        fs::remove_dir_all(&staging)
            .map_err(|error| format!("Unable to clear stale recipe restore staging: {error}"))?;
    }
    if rollback.exists() {
        fs::remove_dir_all(&rollback)
            .map_err(|error| format!("Unable to clear stale recipe restore backup: {error}"))?;
    }
    fs::create_dir_all(&staging)
        .map_err(|error| format!("Unable to create recipe restore staging: {error}"))?;
    for (id, package, icon_svg, webview_js) in &prepared {
        save_recipe_files(&staging, id, package, icon_svg, webview_js)?;
    }

    let had_root = root.exists();
    if had_root {
        fs::rename(&root, &rollback)
            .map_err(|error| format!("Unable to stage existing custom recipes: {error}"))?;
    }
    match fs::rename(&staging, &root) {
        Ok(()) => {
            if rollback.exists() {
                fs::remove_dir_all(&rollback).map_err(|error| {
                    format!(
                        "Custom recipes restored but old recipe backup could not be removed: {error}"
                    )
                })?;
            }
            Ok(prepared.len())
        }
        Err(error) => {
            if had_root && rollback.exists() {
                let _ = fs::rename(&rollback, &root);
            }
            Err(format!("Unable to commit custom recipe restore: {error}"))
        }
    }
}

pub(crate) fn storage_info(app: &AppHandle) -> Result<RecipeStorageInfo, String> {
    let recipes_dir = custom_recipes_dir(app)?;
    let config_dir = recipes_dir
        .parent()
        .ok_or_else(|| "Custom recipe configuration directory has no parent".to_string())?;
    Ok(RecipeStorageInfo {
        config_dir: config_dir.to_string_lossy().into_owned(),
        recipes_dir: recipes_dir.to_string_lossy().into_owned(),
    })
}

fn validate_service_url(service_url: &str) -> Result<(), String> {
    let service_url = service_url.trim();
    if service_url.is_empty() {
        return Err("Recipe service URL is required".into());
    }
    let parsed = tauri::Url::parse(service_url)
        .map_err(|error| format!("Recipe service URL is invalid: {error}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Recipe service URL must use http:// or https://".into());
    }
    if parsed.host_str().is_none() {
        return Err("Recipe service URL must contain a host".into());
    }
    Ok(())
}

fn validate_package(package: &Value) -> Result<(), String> {
    let config = package
        .get("config")
        .and_then(Value::as_object)
        .ok_or_else(|| "Recipe requires an object config block".to_string())?;
    let service_url = config
        .get("serviceURL")
        .and_then(Value::as_str)
        .ok_or_else(|| "Recipe config.serviceURL is required".to_string())?;
    validate_service_url(service_url)?;
    for key in ["hasCustomUrl", "hasTeamId"] {
        if let Some(value) = config.get(key) {
            if !value.is_boolean() {
                return Err(format!("Recipe config.{key} must be boolean"));
            }
        }
    }
    Ok(())
}

fn read_package(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Unable to read recipe {}: {error}", path.display()))?;
    let package: Value = serde_json::from_str(&text)
        .map_err(|error| format!("Invalid recipe JSON {}: {error}", path.display()))?;
    validate_package(&package)?;
    Ok(package)
}

fn custom_recipe_package(app: &AppHandle, recipe_id: &str) -> Result<Option<Value>, String> {
    validate_recipe_id(recipe_id)?;
    let path = custom_recipes_dir(app)?.join(recipe_id).join(PACKAGE_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    read_package(&path).map(Some)
}

pub(crate) fn local_recipe_config(
    app: &AppHandle,
    recipe_id: &str,
) -> Result<Option<Value>, String> {
    if let Some(bundled) = bundled_recipe(recipe_id) {
        return Ok(Some(bundled));
    }
    custom_recipe_package(app, recipe_id)
}

pub(crate) fn local_webview_js(app: &AppHandle, recipe_id: &str) -> Option<String> {
    validate_recipe_id(recipe_id).ok()?;
    if is_bundled_recipe(recipe_id) {
        return None;
    }
    let path = custom_recipes_dir(app)
        .ok()?
        .join(recipe_id)
        .join(WEBVIEW_FILE);
    fs::read_to_string(path).ok()
}

pub(crate) fn local_icon_url(app: &AppHandle, recipe_id: &str) -> Option<String> {
    if validate_recipe_id(recipe_id).is_err() {
        return None;
    }
    if let Some(recipe) = bundled_recipes()
        .into_iter()
        .find(|recipe| recipe.0 == recipe_id)
    {
        return Some(svg_data_uri(&bundled_icon_svg(recipe.0, recipe.1)));
    }
    let path = custom_recipes_dir(app)
        .ok()?
        .join(recipe_id)
        .join(ICON_FILE);
    if let Ok(svg) = fs::read_to_string(path) {
        return Some(svg_data_uri(&svg));
    }
    if let Ok(Some(package)) = custom_recipe_package(app, recipe_id) {
        let name = package
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(recipe_id);
        return Some(svg_data_uri(&generic_icon(name)));
    }
    None
}

fn custom_previews(app: &AppHandle) -> Result<Vec<Value>, String> {
    let root = custom_recipes_dir(app)?;
    if !root.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&root)
        .map_err(|error| format!("Unable to list custom recipes {}: {error}", root.display()))?;
    let mut previews = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if validate_recipe_id(&id).is_err() || is_bundled_recipe(&id) {
            continue;
        }
        let package_path = entry.path().join(PACKAGE_FILE);
        let Ok(package) = read_package(&package_path) else {
            continue;
        };
        let icon_path = entry.path().join(ICON_FILE);
        let icon = fs::read_to_string(icon_path)
            .ok()
            .map(|svg| svg_data_uri(&svg));
        previews.push(preview_from_package(&id, &package, "custom", icon));
    }
    previews.sort_by(|left, right| {
        left.get("name")
            .and_then(Value::as_str)
            .cmp(&right.get("name").and_then(Value::as_str))
    });
    Ok(previews)
}

pub(crate) fn merge_catalog(app: &AppHandle, remote: Option<Value>) -> Result<Value, String> {
    let mut merged = BTreeMap::<String, Value>::new();
    if let Some(Value::Array(recipes)) = remote {
        for recipe in recipes {
            let Some(id) = recipe.get("id").and_then(Value::as_str).map(str::to_owned) else {
                continue;
            };
            if validate_recipe_id(&id).is_err() {
                continue;
            }
            let mut recipe = recipe;
            recipe["source"] = Value::String("remote".into());
            merged.insert(id, recipe);
        }
    }
    for recipe in bundled_previews() {
        if let Some(id) = recipe.get("id").and_then(Value::as_str) {
            merged.insert(id.to_string(), recipe.clone());
        }
    }
    for recipe in custom_previews(app)? {
        if let Some(id) = recipe.get("id").and_then(Value::as_str) {
            merged.insert(id.to_string(), recipe.clone());
        }
    }
    let mut recipes = merged.into_values().collect::<Vec<_>>();
    recipes.sort_by(|left, right| {
        left.get("name")
            .and_then(Value::as_str)
            .cmp(&right.get("name").and_then(Value::as_str))
    });
    Ok(Value::Array(recipes))
}

fn write_optional_file(path: &Path, contents: &str) -> Result<(), String> {
    if contents.trim().is_empty() {
        if path.exists() {
            fs::remove_file(path)
                .map_err(|error| format!("Unable to remove {}: {error}", path.display()))?;
        }
        return Ok(());
    }
    write_atomic(path, contents)
        .map_err(|error| format!("Unable to write {}: {error}", path.display()))
}

fn save_recipe_files(
    root: &Path,
    recipe_id: &str,
    package: &Value,
    icon_svg: &str,
    webview_js: &str,
) -> Result<Value, String> {
    validate_recipe_id(recipe_id)?;
    if is_bundled_recipe(recipe_id) {
        return Err(format!("Recipe id is reserved by Tauridium: {recipe_id}"));
    }
    validate_package(package)?;
    let dir = root.join(recipe_id);
    fs::create_dir_all(&dir).map_err(|error| {
        format!(
            "Unable to create recipe directory {}: {error}",
            dir.display()
        )
    })?;

    // Companion files are committed first; package.json is the discovery marker and is
    // written last so a partially written new recipe is never listed as valid.
    write_optional_file(&dir.join(ICON_FILE), icon_svg)?;
    write_optional_file(&dir.join(WEBVIEW_FILE), webview_js)?;
    let text = serde_json::to_string_pretty(package)
        .map_err(|error| format!("Unable to serialize recipe: {error}"))?;
    write_atomic(&dir.join(PACKAGE_FILE), &format!("{text}\n"))
        .map_err(|error| format!("Unable to write recipe package: {error}"))?;
    Ok(package.clone())
}

pub(crate) fn save_custom_recipe(app: &AppHandle, draft: RecipeDraft) -> Result<Value, String> {
    let id = draft.id.trim().to_ascii_lowercase();
    validate_recipe_id(&id)?;
    if draft.name.trim().is_empty() {
        return Err("Recipe name is required".into());
    }
    validate_service_url(draft.service_url.trim())?;
    let package = json!({
        "id": id,
        "name": draft.name.trim(),
        "description": draft.description.trim(),
        "version": "1.0.0",
        "config": {
            "serviceURL": draft.service_url.trim(),
            "hasCustomUrl": draft.has_custom_url,
            "hasTeamId": draft.has_team_id
        },
        "tauridium": {
            "schemaVersion": 1,
            "local": true
        }
    });
    let root = custom_recipes_dir(app)?;
    save_recipe_files(&root, &id, &package, &draft.icon_svg, &draft.webview_js)
}

fn recipe_id_from_import(package: &Value, source_dir: &Path) -> Result<String, String> {
    if let Some(id) = package.get("id").and_then(Value::as_str) {
        validate_recipe_id(id)?;
        return Ok(id.to_ascii_lowercase());
    }
    let id = source_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            "Imported recipe needs an id field or a valid parent folder name".to_string()
        })?
        .to_ascii_lowercase();
    validate_recipe_id(&id)?;
    Ok(id)
}

pub(crate) fn import_custom_recipe(app: &AppHandle, selected: &Path) -> Result<Value, String> {
    let package_path = if selected.is_dir() {
        selected.join(PACKAGE_FILE)
    } else {
        selected.to_path_buf()
    };
    if package_path.file_name().and_then(|name| name.to_str()) != Some(PACKAGE_FILE) {
        return Err("Select a recipe folder or its package.json".into());
    }
    let source_dir = package_path
        .parent()
        .ok_or_else(|| "Imported package.json has no parent directory".to_string())?;
    let mut package = read_package(&package_path)?;
    let id = recipe_id_from_import(&package, source_dir)?;
    if is_bundled_recipe(&id) {
        return Err(format!("Recipe id is reserved by Tauridium: {id}"));
    }
    package["id"] = Value::String(id.clone());
    let icon_svg = fs::read_to_string(source_dir.join(ICON_FILE)).unwrap_or_default();
    let webview_js = fs::read_to_string(source_dir.join(WEBVIEW_FILE)).unwrap_or_default();
    let root = custom_recipes_dir(app)?;
    save_recipe_files(&root, &id, &package, &icon_svg, &webview_js)?;
    Ok(preview_from_package(
        &id,
        &package,
        "custom",
        (!icon_svg.is_empty()).then(|| svg_data_uri(&icon_svg)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_recipe_urls_are_valid() {
        let mut ids = std::collections::BTreeSet::new();
        for (id, _name, url, _custom, _description) in bundled_recipes() {
            assert!(ids.insert(id), "duplicate bundled recipe id {id}");
            validate_recipe_id(id).unwrap();
            validate_service_url(url).unwrap();
        }
    }

    #[test]
    fn configurable_bundled_recipes_allow_url_override() {
        for id in [
            "custom-website",
            "opencode",
            "tauridium-paperclip",
            "tauridium-kroki",
            "tauridium-foundry-vtt",
            "tauridium-whento",
        ] {
            let recipe = bundled_recipe(id).unwrap();
            assert_eq!(
                recipe
                    .pointer("/config/hasCustomUrl")
                    .and_then(Value::as_bool),
                Some(true)
            );
        }
    }

    #[test]
    fn provider_recipes_use_expected_endpoints() {
        assert_eq!(
            bundled_recipe("nanogpt")
                .unwrap()
                .pointer("/config/serviceURL")
                .and_then(Value::as_str),
            Some("https://nano-gpt.com/chat")
        );
        assert_eq!(
            bundled_recipe("chutes")
                .unwrap()
                .pointer("/config/serviceURL")
                .and_then(Value::as_str),
            Some("https://chutes.ai/chat")
        );
        assert_eq!(
            bundled_recipe("opencode")
                .unwrap()
                .pointer("/config/serviceURL")
                .and_then(Value::as_str),
            Some("https://opencode.ai/go")
        );
    }

    #[test]
    fn patch_0715_public_recipes_use_exported_endpoints_and_icons() {
        let expected = [
            (
                "arli-ai",
                "Arli AI",
                "https://www.arliai.com/account?lang=en",
            ),
            ("porkbun", "Porkbun", "https://porkbun.com/"),
            (
                "deluxhost",
                "DeluxHost",
                "https://dash.deluxhost.net/en/dashboard",
            ),
        ];

        for (id, name, url) in expected {
            let recipe = bundled_recipe(id).unwrap();
            assert_eq!(recipe.get("name").and_then(Value::as_str), Some(name));
            assert_eq!(
                recipe.pointer("/config/serviceURL").and_then(Value::as_str),
                Some(url)
            );
            assert_eq!(
                recipe
                    .pointer("/config/hasCustomUrl")
                    .and_then(Value::as_bool),
                Some(false)
            );
            let icon = bundled_icon_svg(id, name);
            assert!(icon.contains("<svg"));
            assert!(icon.contains("viewBox"));
        }
    }

    #[test]
    fn feature_0418_recipes_use_expected_endpoints_and_custom_instance_policy() {
        let expected = [
            ("woodpecker", "http://localhost:8000/", true),
            ("codeberg", "https://codeberg.org/", false),
            ("sourcehut", "https://sr.ht/", false),
            ("fritzbox", "http://192.168.178.1/", true),
            ("artifacts-mmo", "https://artifactsmmo.com/", false),
            ("lumo", "https://lumo.proton.me/", false),
            ("suno", "https://suno.com/create", false),
            ("midjourney", "https://www.midjourney.com/imagine", false),
            ("sora", "https://sora.chatgpt.com/sunset", false),
            ("grafana", "http://localhost:3000/", true),
            ("graylog", "http://localhost:9000/", true),
            ("kibana", "http://localhost:5601/", true),
            ("anytype", "https://anytype.io/", false),
        ];

        for (id, url, custom) in expected {
            let recipe = bundled_recipe(id).unwrap();
            assert_eq!(
                recipe.pointer("/config/serviceURL").and_then(Value::as_str),
                Some(url),
                "unexpected endpoint for {id}"
            );
            assert_eq!(
                recipe
                    .pointer("/config/hasCustomUrl")
                    .and_then(Value::as_bool),
                Some(custom),
                "unexpected custom-URL policy for {id}"
            );
        }
    }

    #[test]
    fn feature_0418_forge_recipes_support_namespace_workspace_routes() {
        for (id, expected) in [
            ("codeberg", "https://codeberg.org/{teamId}"),
            ("sourcehut", "https://sr.ht/~{teamId}/"),
        ] {
            let recipe = bundled_recipe(id).unwrap();
            assert_eq!(
                recipe.pointer("/config/teamURL").and_then(Value::as_str),
                Some(expected)
            );
            assert_eq!(
                recipe.pointer("/config/hasTeamId").and_then(Value::as_bool),
                Some(true)
            );
        }
    }

    #[test]
    fn opencode_uses_workspace_route_and_plain_title() {
        let recipe = bundled_recipe("opencode").unwrap();
        assert_eq!(recipe.get("name").and_then(Value::as_str), Some("OpenCode"));
        assert_eq!(
            recipe.pointer("/config/teamURL").and_then(Value::as_str),
            Some("https://opencode.ai/workspace/{teamId}/go")
        );
        assert_eq!(
            recipe.pointer("/config/hasTeamId").and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn service_url_rejects_non_http_schemes() {
        assert!(validate_service_url("file:///tmp/test").is_err());
        assert!(validate_service_url("javascript:alert(1)").is_err());
        assert!(validate_service_url("https://example.com").is_ok());
    }

    #[test]
    fn save_recipe_files_round_trips_companion_files() {
        let root =
            std::env::temp_dir().join(format!("tauridium-recipe-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let package = json!({
            "id": "test-local",
            "name": "Test Local",
            "config": { "serviceURL": "https://example.com", "hasCustomUrl": true }
        });
        save_recipe_files(
            &root,
            "test-local",
            &package,
            "<svg></svg>",
            "console.log('ok');",
        )
        .unwrap();
        assert_eq!(
            read_package(&root.join("test-local/package.json")).unwrap()["name"],
            "Test Local"
        );
        assert_eq!(
            fs::read_to_string(root.join("test-local/icon.svg")).unwrap(),
            "<svg></svg>"
        );
        assert_eq!(
            fs::read_to_string(root.join("test-local/webview.js")).unwrap(),
            "console.log('ok');"
        );
        fs::remove_dir_all(root).unwrap();
    }

    struct BackupRecipeFixture(PathBuf);

    impl BackupRecipeFixture {
        fn new() -> Self {
            let mut bytes = [0_u8; 16];
            getrandom::fill(&mut bytes).unwrap();
            let suffix = bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let root = std::env::temp_dir().join(format!("tauridium-recipe-backup-{suffix}"));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for BackupRecipeFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn backup_ignores_legacy_recipe_cache_and_round_trips_committed_recipes() {
        let fixture = BackupRecipeFixture::new();
        let root = fixture.0.join("recipes");
        for revision in [crate::recipe_source::revision(), &"b".repeat(40)] {
            let cache = root.join(revision);
            fs::create_dir_all(&cache).unwrap();
            fs::write(
                cache.join("catalog.json"),
                r#"[{"name":"remote-cache-only"}]"#,
            )
            .unwrap();
            fs::write(cache.join("mail.webview.js"), "remote-cache-only").unwrap();
        }
        // A valid hash-shaped custom ID is still a real recipe, not a cache.
        let custom_id = "a".repeat(40);
        let package = json!({"name": "Personal", "config": {"serviceURL": "https://example.com"}});
        save_recipe_files(
            &root,
            &custom_id,
            &package,
            "<svg>personal</svg>",
            "personal script",
        )
        .unwrap();
        save_recipe_files(&root, "my-mail", &package, "", "").unwrap();
        let pending = root.join("unfinished-import");
        fs::create_dir(&pending).unwrap();
        fs::write(pending.join("icon.svg"), "not committed").unwrap();

        let recipes = backup_custom_recipes_from(&root).unwrap();
        assert_eq!(recipes.len(), 2);
        assert_eq!(recipes[0].id, custom_id);
        assert_eq!(recipes[0].package["id"], custom_id);
        assert_eq!(recipes[0].icon_svg, "<svg>personal</svg>");
        assert_eq!(recipes[0].webview_js, "personal script");
        assert_eq!(recipes[1].id, "my-mail");
        let document = crate::backup::BackupDocument::new(
            env!("CARGO_PKG_VERSION"),
            json!({}),
            json!({"services": [], "workspaces": []}),
            recipes,
        );
        let path = fixture.0.join("manual-backup.json");
        let summary = crate::backup::save(&path, &document).unwrap();
        assert!(summary.integrity_verified);
        assert_eq!(summary.custom_recipe_count, 2);
        let loaded = crate::backup::load(&path).unwrap();
        let restored = prepared_backup_recipes(loaded.custom_recipes()).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].2, "<svg>personal</svg>");
        assert_eq!(restored[0].3, "personal script");
        assert!(!fs::read_to_string(&path)
            .unwrap()
            .contains("remote-cache-only"));
        assert!(root
            .join(crate::recipe_source::revision())
            .join("catalog.json")
            .exists());
        assert!(pending.join("icon.svg").exists());
    }

    #[test]
    fn backup_succeeds_with_only_legacy_caches_or_no_recipes() {
        let fixture = BackupRecipeFixture::new();
        let root = fixture.0.join("recipes");
        assert!(backup_custom_recipes_from(&root).unwrap().is_empty());
        fs::create_dir_all(root.join(crate::recipe_source::revision())).unwrap();
        fs::create_dir(root.join(".uncommitted-recipe")).unwrap();
        assert!(backup_custom_recipes_from(&root).unwrap().is_empty());
    }

    #[test]
    fn backup_rejects_corrupt_committed_packages_instead_of_omitting_them() {
        let fixture = BackupRecipeFixture::new();
        let recipe = fixture.0.join("my-mail");
        fs::create_dir(&recipe).unwrap();
        let package = recipe.join(PACKAGE_FILE);
        fs::write(&package, "not JSON").unwrap();
        assert!(backup_custom_recipes_from(&fixture.0)
            .unwrap_err()
            .contains("Invalid recipe JSON"));
        fs::write(&package, r#"{"config":{"serviceURL":"file:///private"}}"#).unwrap();
        assert!(backup_custom_recipes_from(&fixture.0)
            .unwrap_err()
            .contains("http:// or https://"));
    }

    #[test]
    fn backup_rejects_nonfiles_and_unreadable_companions() {
        let fixture = BackupRecipeFixture::new();
        let package = json!({"config":{"serviceURL":"https://example.com"}});
        save_recipe_files(&fixture.0, "my-mail", &package, "", "").unwrap();
        let recipe = fixture.0.join("my-mail");
        for name in [ICON_FILE, WEBVIEW_FILE] {
            fs::write(recipe.join(name), [0xff]).unwrap();
            assert!(backup_custom_recipes_from(&fixture.0)
                .unwrap_err()
                .contains("Unable to read recipe"));
            fs::remove_file(recipe.join(name)).unwrap();
            fs::create_dir(recipe.join(name)).unwrap();
            assert!(backup_custom_recipes_from(&fixture.0)
                .unwrap_err()
                .contains("regular, unlinked file"));
            fs::remove_dir(recipe.join(name)).unwrap();
        }
        fs::remove_file(recipe.join(PACKAGE_FILE)).unwrap();
        fs::create_dir(recipe.join(PACKAGE_FILE)).unwrap();
        assert!(backup_custom_recipes_from(&fixture.0)
            .unwrap_err()
            .contains("regular, unlinked file"));
    }

    #[cfg(unix)]
    #[test]
    fn backup_does_not_follow_recipe_file_links() {
        use std::os::unix::fs::symlink;
        let fixture = BackupRecipeFixture::new();
        let root = fixture.0.join("recipes");
        let package = json!({"config":{"serviceURL":"https://example.com"}});
        save_recipe_files(&root, "my-mail", &package, "", "").unwrap();
        let target = fixture.0.join("outside.txt");
        fs::write(&target, "synthetic outside content").unwrap();
        for name in [ICON_FILE, WEBVIEW_FILE, PACKAGE_FILE] {
            let path = root.join("my-mail").join(name);
            if path.exists() {
                fs::remove_file(&path).unwrap();
            }
            symlink(&target, &path).unwrap();
            assert!(backup_custom_recipes_from(&root)
                .unwrap_err()
                .contains("regular, unlinked file"));
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn backup_recipe_preflight_canonicalizes_package_identity() {
        let backups = vec![CustomRecipeBackup {
            id: "local-ai".into(),
            package: json!({
                "id": "stale-id",
                "name": "Local AI",
                "config": { "serviceURL": "https://example.com" }
            }),
            icon_svg: String::new(),
            webview_js: String::new(),
        }];
        let prepared = prepared_backup_recipes(&backups).unwrap();
        assert_eq!(prepared[0].0, "local-ai");
        assert_eq!(prepared[0].1["id"], "local-ai");
    }

    #[test]
    fn backup_recipe_preflight_rejects_duplicate_ids() {
        let backup = CustomRecipeBackup {
            id: "local-ai".into(),
            package: json!({
                "id": "local-ai",
                "name": "Local AI",
                "config": { "serviceURL": "https://example.com" }
            }),
            icon_svg: String::new(),
            webview_js: String::new(),
        };
        assert!(validate_custom_recipe_backups(&[backup.clone(), backup]).is_err());
    }

    #[test]
    fn backup_recipe_merge_preserves_unrelated_recipes_and_overrides_matching_ids() {
        let current = vec![
            CustomRecipeBackup {
                id: "keep".into(),
                package: json!({
                    "id": "keep",
                    "name": "Keep",
                    "config": {"serviceURL": "https://keep.example"}
                }),
                icon_svg: String::new(),
                webview_js: String::new(),
            },
            CustomRecipeBackup {
                id: "replace".into(),
                package: json!({
                    "id": "replace",
                    "name": "Old",
                    "config": {"serviceURL": "https://old.example"}
                }),
                icon_svg: String::new(),
                webview_js: String::new(),
            },
        ];
        let incoming = vec![CustomRecipeBackup {
            id: "replace".into(),
            package: json!({
                "id": "replace",
                "name": "New",
                "config": {"serviceURL": "https://new.example"}
            }),
            icon_svg: String::new(),
            webview_js: String::new(),
        }];
        let merged = merge_custom_recipe_backups(&current, &incoming).unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "keep");
        assert_eq!(merged[1].package["name"], "New");
    }

    #[test]
    fn interrupted_recipe_restore_recovers_or_cleans_transaction_artifacts() {
        let root = std::env::temp_dir().join(format!(
            "tauridium-recipe-recovery-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let (staging, rollback) = recipe_swap_paths(&root).unwrap();
        fs::create_dir_all(&rollback).unwrap();
        fs::write(rollback.join("marker"), "old").unwrap();
        recover_interrupted_recipe_restore(&root).unwrap();
        assert!(root.join("marker").exists());
        assert!(!rollback.exists());

        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("marker"), "partial").unwrap();
        fs::create_dir_all(&rollback).unwrap();
        recover_interrupted_recipe_restore(&root).unwrap();
        assert!(!staging.exists());
        assert!(!rollback.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_recipe_preflight_rejects_reserved_ids() {
        let backups = vec![CustomRecipeBackup {
            id: "nanogpt".into(),
            package: bundled_recipe("nanogpt").unwrap(),
            icon_svg: String::new(),
            webview_js: String::new(),
        }];
        assert!(validate_custom_recipe_backups(&backups).is_err());
    }

    #[test]
    fn reserved_bundled_ids_cannot_be_saved_as_custom() {
        let root = std::env::temp_dir().join("tauridium-reserved-recipe-test");
        let package = bundled_recipe("nanogpt").unwrap();
        assert!(save_recipe_files(&root, "nanogpt", &package, "", "").is_err());
    }
}
