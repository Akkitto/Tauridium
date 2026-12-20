import type { PreloadOutcome } from "./controllers/servicePreload";
import type { ServiceLifecycleExplanation } from "./serviceLifecycle";
import { invoke } from "@tauri-apps/api/core";
import type { DownloadRevealOutcome } from "./downloadReveal";

export interface RecentDownload {
  id: number;
  filename: string;
  canShowInFolder: boolean;
  earlierSession: boolean;
}

export interface RecentDownloadsSnapshot {
  items: RecentDownload[];
  keepBetweenSessions: boolean;
  retentionAvailable: boolean;
  storageProblem: boolean;
}

export const getRecentDownloads = () => invoke<RecentDownloadsSnapshot>("get_recent_downloads");
export const setRecentDownloadRetention = (keepBetweenSessions: boolean) =>
  invoke<RecentDownloadsSnapshot>("set_recent_download_retention", { keepBetweenSessions });
export const clearRecentDownloads = () => invoke<void>("clear_recent_downloads");
export const revealRecentDownload = (id: number) => invoke<DownloadRevealOutcome>("reveal_recent_download", { id });

// Models mirror the Ferdium server API (/v1).
export interface MeUser {
  email: string;
  firstname: string;
  lastname: string;
  id: string;
  locale?: string;
  local?: boolean;
  [k: string]: unknown;
}

export interface Service {
  id: string;
  name: string;
  recipeId: string;
  iconUrl: string | null;
  isEnabled: boolean;
  isMuted?: boolean;
  isNotificationEnabled?: boolean;
  isBadgeEnabled?: boolean;
  isMediaBadgeEnabled?: boolean;
  isIndirectMessageBadgeEnabled?: boolean;
  isHibernationEnabled?: boolean;
  isWakeUpEnabled?: boolean;
  trapLinkClicks?: boolean;
  useFavicon?: boolean;
  isDarkModeEnabled?: boolean;
  isProgressbarEnabled?: boolean;
  onlyShowFavoritesInUnreadCount?: boolean;
  darkReaderBrightness?: number;
  darkReaderContrast?: number;
  darkReaderSepia?: number;
  isProxyFeatureEnabled?: boolean;
  proxyHost?: string;
  proxyPort?: string | number;
  proxyUser?: string;
  proxyPassword?: string;
  customUrl?: string;
  team?: string;
  userAgentPref?: string;
  order?: number;
  workspaces?: string[];
  isLocalRecipe?: boolean;
  [k: string]: unknown;
}

export interface RecipePreview {
  id: string;
  name: string;
  description?: string;
  source?: "bundled" | "custom" | "remote";
  icons?: { svg?: string };
  [k: string]: unknown;
}

export interface RecipeDraft {
  id: string;
  name: string;
  serviceUrl: string;
  description: string;
  hasCustomUrl: boolean;
  hasTeamId: boolean;
  iconSvg: string;
  webviewJs: string;
}

export interface RecipeStorageInfo {
  configDir: string;
  recipesDir: string;
}

export interface Workspace {
  id: string;
  name: string;
  order: number;
  services: string[];
  userId: number | string;
  iconUrl?: string | null;
}

export const DEFAULT_SERVER = "https://api.ferdium.org";

// All HTTP requests originate from Rust (no CORS issue; the token stays outside JavaScript).
export function login(
  server: string,
  email: string,
  password: string,
  rememberSession = true,
  allowInsecureServer = false,
): Promise<MeUser> {
  return invoke("login", { server, email, password, rememberSession, allowInsecureServer });
}

export function startLocalSession(): Promise<MeUser> {
  return invoke("start_local_session");
}

export function getServices(): Promise<Service[]> {
  return invoke("get_services");
}

export function getWorkspaces(): Promise<Workspace[]> {
  return invoke("get_workspaces");
}

// Restore a saved session (rejects when missing or expired).
export function restoreSession(): Promise<MeUser> {
  return invoke("restore_session");
}

export function logout(): Promise<void> {
  return invoke("logout");
}

// Phase 2: show the active service in an isolated child webview.
// Dark-mode settings sent to the backend (null when disabled, so Dark Reader is not injected).
function darkArg(s: Service) {
  return s.isDarkModeEnabled
    ? {
        enabled: true,
        brightness: s.darkReaderBrightness ?? null,
        contrast: s.darkReaderContrast ?? null,
        sepia: s.darkReaderSepia ?? null,
      }
    : null;
}

function serviceViewRequest(s: Service, workspaceId: string | null = null) {
  return {
    serviceId: s.id,
    recipeId: s.recipeId,
    customUrl: (s.customUrl as string | undefined) ?? null,
    team: (s.team as string | undefined) ?? null,
    userAgentPref: (s.userAgentPref as string | undefined) ?? null,
    openLinksExternally: s.trapLinkClicks === true,
    workspaceId,
    dark: darkArg(s),
  };
}

export function showService(s: Service, workspaceId: string | null = null): Promise<void> {
  return invoke("show_service", { request: serviceViewRequest(s, workspaceId) });
}

// Preload a service off-screen for near-instant switching.
export function preloadService(s: Service): Promise<PreloadOutcome> {
  return invoke("preload_service", { request: serviceViewRequest(s, null) });
}

export function reloadInactiveService(s: Service): Promise<PreloadOutcome> {
  return invoke("preload_service", { request: serviceViewRequest(s, null), explicitReload: true });
}

export function getServiceLifecycle(serviceId: string): Promise<ServiceLifecycleExplanation> {
  return invoke("get_service_lifecycle", { serviceId });
}

export function setServiceSuspension(service: Service, idleSeconds: number | null): Promise<AppSettings> {
  return invoke("set_service_suspension", { request: serviceViewRequest(service), idleSeconds });
}

export function closeService(serviceId: string): Promise<void> {
  return invoke("close_service", { serviceId });
}

export function hibernateService(serviceId: string): Promise<boolean> {
  return invoke("close_service", { serviceId, onlyIfInactive: true });
}

export function closeServices(): Promise<void> {
  return invoke("close_services");
}

export function hideServices(): Promise<void> {
  return invoke("hide_all_services");
}

export interface AppMetadata {
  name: string;
  version: string;
  description: string;
  repository: string;
  license: string;
  author: string;
}

export function getAppMetadata(): Promise<AppMetadata> {
  return invoke("get_app_metadata");
}

/** An allowlisted native report; no renderer-supplied data or clipboard reads. */
export function getSupportInformation(): Promise<string> {
  return invoke("get_support_information");
}

export function copySupportInformation(): Promise<string> {
  return invoke("copy_support_information");
}

export function openExternalUrl(url: string): Promise<void> {
  return invoke("open_external_url", { url });
}

export function reloadActiveService(): Promise<void> {
  return invoke("reload_active_service_command");
}

export function reloadTauridium(): Promise<void> {
  return invoke("reload_app_command");
}

export function showServiceToastOverlay(serviceId: string, message: string): Promise<void> {
  return invoke("show_service_toast_overlay", { serviceId, message });
}

export function toggleDeveloperTools(): Promise<void> {
  return invoke("toggle_devtools_command");
}

export function setServiceZoom(serviceId: string, zoomPercent: number): Promise<AppSettings> {
  return invoke("set_service_zoom", { serviceId, zoomPercent });
}

// Push service notification/mute/badge settings respected by the Rust poller.
export function requestUnreadSnapshot(reset: boolean): Promise<void> {
  return invoke("request_unread_snapshot", { reset });
}

export function setServiceFlags(s: Service): Promise<void> {
  return invoke("set_service_flags", {
    request: {
      serviceId: s.id,
      notif: s.isNotificationEnabled !== false,
      muted: s.isMuted === true,
      badge: s.isBadgeEnabled !== false,
      indirectBadge: s.isIndirectMessageBadgeEnabled === true,
      hibernation: s.isHibernationEnabled === true,
      backgroundRequired: s.isMediaBadgeEnabled === true || s.isWakeUpEnabled === true,
    },
  });
}

export function updateService(
  serviceId: string,
  patch: Record<string, unknown>,
): Promise<unknown> {
  return invoke("update_service", { serviceId, patch });
}

export function createService(name: string, recipeId: string): Promise<unknown> {
  return invoke("create_service", { name, recipeId });
}

export function createCustomWebsiteService(name: string, url: string): Promise<unknown> {
  return invoke("create_custom_website_service", { name, url });
}

export function deleteService(serviceId: string): Promise<void> {
  return invoke("delete_service", { serviceId });
}

// Clear a service cache/session by closing its webview and purging persistent storage.
export function clearServiceCache(serviceId: string): Promise<void> {
  return invoke("clear_service_cache", { serviceId });
}

export function getServiceIcon(
  service: Service,
  force = false,
  preferWebsiteIcon = service.useFavicon === true,
): Promise<string | null> {
  return invoke("get_service_icon", {
    request: {
      serviceId: service.id,
      recipeId: service.recipeId,
      customUrl: service.customUrl ?? null,
      team: service.team ?? null,
      preferWebsiteIcon,
    },
    force,
  });
}

export function copyServiceIconCache(sourceServiceId: string, targetServiceId: string): Promise<void> {
  return invoke("copy_service_icon_cache", { sourceServiceId, targetServiceId });
}

export function fetchWorkspaceIconUrl(url: string): Promise<string> {
  return invoke("fetch_workspace_icon_url", { url });
}

export function fetchServiceIconUrl(serviceId: string, url: string): Promise<string> {
  return invoke("fetch_service_icon_url", { serviceId, url });
}

export function clearSandbox(sandboxId: string): Promise<void> {
  return invoke("clear_sandbox", { sandboxId });
}

export function listRecipes(): Promise<RecipePreview[]> {
  return invoke("list_recipes");
}

export function getRecipeStorageInfo(): Promise<RecipeStorageInfo> {
  return invoke("get_recipe_storage_info");
}

export function saveCustomRecipe(draft: RecipeDraft): Promise<unknown> {
  return invoke("save_custom_recipe", { draft });
}

export function importCustomRecipe(path: string, trustedCode = false): Promise<RecipePreview> {
  return invoke("import_custom_recipe", { path, trustedCode });
}

export function createWorkspace(name: string): Promise<Workspace> {
  return invoke("create_workspace", { name });
}

export function updateWorkspace(
  workspaceId: string,
  name: string,
  services: string[],
): Promise<Workspace> {
  return invoke("update_workspace", { workspaceId, name, services });
}

export function deleteWorkspace(workspaceId: string): Promise<void> {
  return invoke("delete_workspace", { workspaceId });
}

export interface ServiceCustomUrlTemplate {
  enabled: boolean;
  customId1: string;
  customId2: string;
}

export interface DownloadPreferenceOverride {
  directory: string;
  askEachDownload: boolean;
}

export interface DistributionInfo {
  mode: "native" | "flatpak" | "nix" | "system-package";
  updaterManagedExternally: boolean;
  portalFileAccess: boolean;
  portalNotifications: boolean;
  portalAutostart: boolean;
  downloadsRequireDestination: boolean;
  automaticBackupsUsePrivateStorage: boolean;
}

export function getDistributionInfo(): Promise<DistributionInfo> {
  return invoke("get_distribution_info");
}

export interface AppSettings {
  autostart: boolean;
  startMinimized: boolean;
  theme: "dark" | "light" | "oled" | "system";
  accentColor: string;
  customAccentColors: string[];
  closeToSystemTray: boolean;
  privateNotifications: boolean;
  showDisabledServices: boolean;
  showServiceName: boolean;
  showMessageBadgeWhenMuted: boolean;
  showWorkspaceInWindowTitle: boolean;
  showWorkspaceInTaskbarTitle: boolean;
  customTitleTemplatesEnabled: boolean;
  unifiedTitleBar: boolean;
  windowTitleTemplate: string;
  taskbarTitleTemplate: string;
  userAgentPref: string;
  sidebarWidth: number;
  sidebarWidthMode: "pixels" | "percent";
  sidebarWidthPercent: number;
  sidebarCollapsed: boolean;
  defaultSidebarCollapsed: boolean;
  restoreLastSidebarStateOnStartup: boolean;
  customSidebarWidths: number[];
  collapsedServiceSpacing: number;
  expandedServiceSpacing: number;
  iconSize: number;
  grayscaleServices: boolean;
  grayscaleDim: number;
  sidebarServicesLocation: "top" | "center" | "bottom";
  hibernationTimer: number;
  adaptiveWebviewLifecycle: boolean;
  webviewResidencyBudget: number;
  performanceMode: "feature" | "balanced" | "performance";
  serviceNotificationIntervalSeconds: number;
  preloadServices: boolean;
  fetchMissingServiceIcons: boolean;
  reloadToasts: boolean;
  prettyServiceContextMenu: boolean;
  prewarmServiceContextMenu: boolean;
  sidebarServiceDragReorder: boolean;
  captureServiceShortcuts: boolean;
  serviceShortcutCaptureOverrides: Record<string, boolean>;
  customUrlTemplatesEnabled: boolean;
  serviceCustomUrlTemplates: Record<string, ServiceCustomUrlTemplate>;
  serviceIconInversions: Record<string, boolean>;
  trackingPreventionExceptions: Record<string, boolean>;
  serviceZoomLevels: Record<string, number>;
  serviceWebviewSuspension: Record<string, { recipeId: string; origin: string; idleSeconds: number }>;
  serviceOrder: string[];
  workspaceOrder: string[];
  workspaceQuickSwitchOrder: "custom" | "customReverse" | "alphabetical" | "alphabeticalReverse" | "recent" | "recentReverse";
  defaultWorkspaceId: string;
  restoreLastWorkspaceOnStartup: boolean;
  lastWorkspaceId: string;
  workspaceLastUsed: Record<string, number>;
  workspaceIcons: Record<string, string>;
  downloadDirectory: string;
  askEachDownload: boolean;
  serviceDownloadSettings: Record<string, DownloadPreferenceOverride>;
  showDownloadsInSidebar: boolean;
  downloadToasts: boolean;
  downloadToastLocation: "none" | "directory" | "full" | "partial";
  downloadToastParentLevels: number;
  downloadToastDuration: 0 | 8 | 15 | 30;
  workspaceDownloadSettings: Record<string, DownloadPreferenceOverride>;
  keybindings: Record<string, string>;
  sandboxes: SandboxDefinition[];
  serviceSandboxes: Record<string, string>;
  automaticBackupSchedule: "off" | "startup" | "daily" | "weekly" | "monthly";
  automaticBackupDirectory: string;
  automaticBackupRetentionMode: "count" | "age" | "countAndAge" | "tiered";
  automaticBackupRetention: number;
  automaticBackupMaxAgeDays: number;
  lastAutomaticBackupAt: number;
  [k: string]: unknown;
}

export interface SandboxDefinition {
  id: string;
  name: string;
}

export function setSidebarWidth(width: number): Promise<void> {
  return invoke("set_sidebar_width", { width });
}

export function setPresentationTitles(
  windowTitle: string,
  taskbarTitle: string,
): Promise<void> {
  return invoke("set_presentation_titles", { windowTitle, taskbarTitle });
}

export function getAppSettings(): Promise<AppSettings> {
  return invoke("get_app_settings");
}

export function setServiceOrder(serviceIds: string[]): Promise<AppSettings> {
  return invoke("set_service_order", { serviceIds });
}

export function setWorkspaceOrder(workspaceIds: string[]): Promise<AppSettings> {
  return invoke("set_workspace_order", { workspaceIds });
}

export interface NativeServiceMenuEntry {
  id: string;
  name: string;
  enabled: boolean;
}

export function syncServicesMenu(services: NativeServiceMenuEntry[]): Promise<void> {
  return invoke("sync_services_menu", { services });
}

export function setAppSettings(
  patch: Partial<AppSettings>,
): Promise<AppSettings> {
  return invoke("set_app_settings", { patch });
}

export interface BackupSummary {
  path: string;
  schema: number;
  sourceSchema: number;
  integrityVerified: boolean;
  customRecipeCount: number;
  serviceCount: number;
  workspaceCount: number;
  recoveryBackupPath?: string;
  warnings?: string[];
}

export function exportBackup(path: string): Promise<BackupSummary> {
  return invoke("export_backup", { path });
}

export function restoreBackup(path: string): Promise<BackupSummary> {
  return invoke("restore_backup", { path });
}

export function createAutomaticBackup(filename: string): Promise<BackupSummary> {
  return invoke("create_automatic_backup", { filename });
}

export interface PortablePayload {
  services: Service[];
  workspaces: Workspace[];
  sandboxes: SandboxDefinition[];
  serviceSandboxes: Record<string, string>;
}

export interface PortableSummary {
  path: string;
  kind: "sandbox" | "sandboxes" | "workspace" | "workspaces";
  serviceCount: number;
  workspaceCount: number;
  sandboxCount: number;
  customRecipeCount: number;
  integrityVerified: boolean;
}

export function exportPortableBundle(
  path: string,
  kind: PortableSummary["kind"],
  payload: PortablePayload,
): Promise<PortableSummary> {
  return invoke("export_portable_bundle", { path, kind, payload });
}

export interface ServiceExportRequest {
  services: Service[];
  includeAllPersonalRecipes: boolean;
  includeSensitiveRecipeScripts: boolean;
}

export interface ServiceExportSummary {
  path: string;
  serviceCount: number;
  portableRecipeCount: number;
  serviceIconCount: number;
  includeAllPersonalRecipes: boolean;
  archiveSha256: string;
  integrityVerified: boolean;
}

export function exportServiceBundle(
  path: string,
  request: ServiceExportRequest,
): Promise<ServiceExportSummary> {
  return invoke("export_service_bundle", { path, request });
}

export interface AuditEntry {
  timestampUnixMs: number;
  level: "info" | "warning" | "error" | string;
  category: string;
  action: string;
  outcome: string;
  message: string;
  details: unknown;
}

export interface AuditLogPage {
  entries: AuditEntry[];
  nextCursor: string | null;
  hasMore: boolean;
}

export function getAuditLog(limit = 500): Promise<AuditEntry[]> {
  return invoke("get_audit_log", { limit });
}

export function getAuditLogPage(
  cursor: string | null = null,
  limit = 100,
): Promise<AuditLogPage> {
  return invoke("get_audit_log_page", { cursor, limit });
}

export function exportAuditLog(path: string): Promise<number> {
  return invoke("export_audit_log", { path });
}

export function clearAuditLog(): Promise<void> {
  return invoke("clear_audit_log");
}

export interface WindowChrome {
  enabled: boolean;
  supported: boolean;
  requested: boolean;
  fallback: boolean;
  title: string;
  theme: "dark" | "light" | "oled";
  active: boolean;
}

export function getWindowChrome(): Promise<WindowChrome> {
  return invoke("get_window_chrome");
}

export function openWindowMenu(index: number, x: number): Promise<void> {
  return invoke("open_window_menu", { index, x });
}

export function focusWindowContent(): Promise<void> {
  return invoke("focus_window_content");
}

// Only the main renderer prepares/presents a popup; its renderer has a separate
// exact capability for measurement and selection of the Rust-bound target.
export const prepareServiceMenu = (request: import("./serviceMenu").ServiceMenuRequest) => invoke<number>("prepare_service_menu", { request });
export const presentServiceMenu = (id: number) => invoke<boolean>("present_service_menu", { id });
export const closeServiceMenu = (id: number, restoreFocus: boolean) => invoke<void>("close_service_menu", { id, restoreFocus });
